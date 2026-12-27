//! A reference an alias creates inside a holder is in that holder's
//! inventory, and stays that reference wherever the item goes (#514).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle};

use crate::common::*;

const ITEM: u32 = 0x810;
const CHEST_BASE: u32 = 0x811;
const GUARD_BASE: u32 = 0x812;
const CHEST: u32 = 0xA10;
const GUARD: u32 = 0xA11;
/// An item placed loose by its record.
const PLACED: u32 = 0xA12;
const QUEST: u32 = 0xD20;
/// A quest that refuses to start after making its item.
const REFUSED: u32 = 0xD21;
/// A quest whose made items are Initially Disabled.
const LATER: u32 = 0xD22;

/// Aliases: 0 the chest, 1 an item made in it, 2 the guard, 3 one in it.
fn quest_aliases(required_nothing: bool) -> Vec<u8> {
    let made = |id: u32, at: u32| {
        [
            sub(b"ALST", &u32s(id)),
            sub(b"ALID", &zstr("Made")),
            sub(b"FNAM", &u32s(0)),
            sub(b"ALCO", &u32s(ITEM)),
            sub(b"ALCA", &u32s(0x8000_0000 | at)),
            sub(b"ALED", &[]),
        ]
        .concat()
    };
    let mut v = [
        alias(0, "Chest", b"ALFR", CHEST),
        made(1, 0),
        alias(2, "Guard", b"ALFR", GUARD),
        made(3, 2),
    ]
    .concat();
    if required_nothing {
        v.extend(alias(4, "Nothing", b"ALFR", 0));
    }
    v
}

/// Aliases: 0 the chest, 1 an item made at it, 2 one made in it, both
/// Initially Disabled.
fn later_aliases() -> Vec<u8> {
    let made = |id: u32, at: u32| {
        [
            sub(b"ALST", &u32s(id)),
            sub(b"ALID", &zstr("Later")),
            sub(b"FNAM", &u32s(0x8000)),
            sub(b"ALCO", &u32s(ITEM)),
            sub(b"ALCA", &u32s(at)),
            sub(b"ALED", &[]),
        ]
        .concat()
    };
    [
        alias(0, "Chest", b"ALFR", CHEST),
        made(1, 0),
        made(2, 0x8000_0000),
    ]
    .concat()
}

fn booted() -> (Runtime, MemoryLog) {
    let vmad = quest_vmad(&[], "", &[], QUEST, &[(1, "ItemScript")]);
    let quest = [
        sub(b"EDID", &zstr("Held")),
        sub(b"VMAD", &vmad),
        sub(b"DNAM", &dnam(0)),
        sub(b"QOBJ", &10u16.to_le_bytes()),
        sub(b"FNAM", &u32s(0)),
        sub(b"NNAM", &zstr("Get it.")),
        sub(b"QSTA", &[1, 0, 0, 0, 0, 0, 0, 0]),
        quest_aliases(false),
    ]
    .concat();
    let refused = [
        sub(b"EDID", &zstr("Refused")),
        sub(b"DNAM", &dnam(0)),
        quest_aliases(true),
    ]
    .concat();
    let named = |sig: &[u8; 4], id| record(sig, 0, id, &sub(b"EDID", &zstr("X")));
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"MISC", 0, &named(b"MISC", ITEM)));
    file.extend(group(*b"CONT", 0, &named(b"CONT", CHEST_BASE)));
    file.extend(group(*b"NPC_", 0, &named(b"NPC_", GUARD_BASE)));
    let refs = [
        placed(
            b"REFR",
            CHEST,
            0x400,
            CHEST_BASE,
            [10.0, 0.0, 0.0],
            None,
            None,
        ),
        placed(
            b"ACHR",
            GUARD,
            0x400,
            GUARD_BASE,
            [20.0, 0.0, 0.0],
            None,
            None,
        ),
        placed(b"REFR", PLACED, 0x400, ITEM, [30.0, 0.0, 0.0], None, None),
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
            record(
                b"QUST",
                0,
                LATER,
                &[
                    sub(b"EDID", &zstr("Later")),
                    sub(b"DNAM", &dnam(0)),
                    later_aliases(),
                ]
                .concat(),
            ),
        ]
        .concat(),
    ));
    let script = Script::new("ItemScript").extends("ReferenceAlias").func(
        "",
        "OnContainerChanged",
        event(&trace("moved")),
    );
    let mut src = MemorySource::default();
    for s in library().iter().chain([&script]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let world = world_of(vec![("Test.esm", file)]);
    let mut rt = Runtime::new(world, src, log.clone());
    assert!(rt.start_quest(gid(QUEST)));
    rt.run_ops(100_000);
    rt.take_messages();
    (rt, log)
}

fn moves(rt: &mut Runtime) -> usize {
    rt.run_ops(100_000);
    rt.take_messages()
        .into_iter()
        .filter(|m| matches!(m, Message::Trace { text, .. } if text == "moved"))
        .count()
}

fn targets(rt: &mut Runtime) -> Vec<sky_loadorder::GlobalFormId> {
    let t = rt.objective_targets(gid(QUEST), 10);
    t.iter().map(|t| t.reference).collect()
}

fn show(rt: &mut Runtime) {
    let quest = ObjRef::new(form_handle(gid(QUEST)), "Quest");
    call(
        rt,
        quest,
        "SetObjectiveDisplayed",
        vec![Value::Int(10), true.into()],
    );
}

#[test]
fn an_item_made_inside_a_holder_is_in_its_inventory_as_that_reference() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let other = rt.alias_ref(gid(QUEST), 3).expect("filled");
    assert_eq!(rt.item_count(gid(CHEST), item), 1);
    assert_eq!(rt.item_count(gid(GUARD), item), 1);
    assert!(rt.is_held(made) && rt.is_held(other));
    assert_eq!(rt.loose_item(made), None, "not lying about");
    show(&mut rt);
    assert_eq!(targets(&mut rt), [gid(CHEST)], "whoever has it");
    let player = rt.player();
    // Taken, dropped, picked up, sold: the same reference each time.
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    assert_eq!(moves(&mut rt), 1);
    assert_eq!(targets(&mut rt), [], "the player has it");
    assert_eq!(rt.drop_item(player, item, 1), Some(made));
    assert_eq!(moves(&mut rt), 1);
    assert_eq!(targets(&mut rt), [made], "lying there");
    assert!(rt.pick_up(made, player).is_some());
    assert_eq!(rt.transfer(player, gid(GUARD), item, 1), 1);
    assert_eq!(moves(&mut rt), 2);
    assert_eq!(targets(&mut rt), [gid(GUARD)]);
    // Two there now: both go, each as itself.
    assert_eq!(rt.transfer(gid(GUARD), player, item, 2), 2);
    assert_eq!(moves(&mut rt), 1, "alias 1's");
    assert!(rt.is_held(made) && rt.is_held(other));
    assert_eq!(rt.drop_item(player, item, 1), Some(made));
    assert_eq!(rt.drop_item(player, item, 1), Some(other));
}

#[test]
fn a_quests_reference_stays_with_the_last_of_its_form() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let player = rt.player();
    // Two plain ones beside it: they are the first to go.
    rt.add_item(gid(CHEST), item, 2);
    assert_eq!(rt.transfer(gid(CHEST), player, item, 2), 2);
    assert_eq!(moves(&mut rt), 0, "still in the chest");
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    assert_eq!(moves(&mut rt), 1);
    // All three dropped at once lie as that reference.
    assert_eq!(rt.drop_item(player, item, 3), Some(made));
    assert!(rt.pick_up(made, player).is_some());
    assert_eq!(rt.item_count(player, item), 3);
    // Spent without a destination and given anew: nothing is left over to
    // be followed.
    assert_eq!(rt.remove_item(player, item, 3), 3);
    moves(&mut rt);
    assert_eq!(rt.transfer(player, gid(CHEST), item, 1), 0);
    assert_eq!(moves(&mut rt), 0, "none to hand over");
    assert_eq!(rt.add_item(player, item, 1), 1);
    assert_eq!(rt.transfer(player, gid(GUARD), item, 1), 1);
}

/// `AddItem` of the reference takes it out of whoever has it (CK wiki
/// "AddItem - ObjectReference"), as `DA05SindingScript` does with the skin.
#[test]
fn a_script_adds_the_held_reference_to_another_inventory() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let player = rt.player();
    let who = ObjRef::new(form_handle(player), "Actor");
    let what = Value::Object(ObjRef::new(form_handle(made), "ObjectReference"));
    let args = vec![what, Value::Int(1), true.into()];
    call(&mut rt, who, "AddItem", args);
    assert_eq!(rt.item_count(gid(CHEST), item), 0);
    assert_eq!(rt.item_count(player, item), 1);
    assert_eq!(moves(&mut rt), 1);
    assert_eq!(rt.pick_up(made, gid(GUARD)), None, "nobody picks it up");
    assert_eq!(rt.drop_item(player, item, 1), Some(made));
}

#[test]
fn a_saved_held_item_is_still_itself_after_a_load() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert_eq!(copy.alias_ref(gid(QUEST), 1), Some(made));
    assert!(copy.is_held(made));
    assert_eq!(copy.item_count(gid(CHEST), item), 1, "not added twice");
    let player = copy.player();
    assert_eq!(copy.transfer(gid(CHEST), player, item, 1), 1);
    assert_eq!(copy.drop_item(player, item, 1), Some(made));
}

#[test]
fn a_quest_that_refuses_to_start_puts_nothing_anywhere() {
    let (mut rt, _) = booted();
    assert!(!rt.start_quest(gid(REFUSED)));
    assert_eq!(rt.item_count(gid(CHEST), gid(ITEM)), 1, "only the other's");
}

#[test]
fn a_reset_container_and_a_deleted_holder_keep_the_item() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let chest = ObjRef::new(form_handle(gid(CHEST)), "ObjectReference");
    call(&mut rt, chest, "Reset", vec![Value::None]);
    assert_eq!(rt.item_count(gid(CHEST), item), 1);
    // Given to one made at play, which then goes.
    let holder = rt.place_at(gid(GUARD_BASE), gid(GUARD), 1).expect("placed");
    assert_eq!(rt.transfer(gid(CHEST), holder, item, 1), 1);
    assert!(rt.delete_reference(holder));
    assert!(!rt.is_held(made));
    let lying = rt.loose_item(made).expect("lies where its holder was");
    assert_eq!(lying.base, item);
}

fn object(id: sky_loadorder::GlobalFormId) -> Value {
    Value::Object(ObjRef::new(form_handle(id), "ObjectReference"))
}

/// Calls `function` on the reference `on`.
fn on(rt: &mut Runtime, on: sky_loadorder::GlobalFormId, function: &str, args: Vec<Value>) {
    let who = ObjRef::new(form_handle(on), "ObjectReference");
    call(rt, who, function, args);
}

fn remove(
    rt: &mut Runtime,
    from: sky_loadorder::GlobalFormId,
    what: sky_loadorder::GlobalFormId,
    to: Value,
) {
    let args = vec![object(what), Value::Int(1), true.into(), to];
    on(rt, from, "RemoveItem", args);
}

/// `RemoveItem` of the reference takes that one out and deletes it, or
/// moves it to the other container (CK wiki "RemoveItem -
/// ObjectReference").
#[test]
fn a_script_removes_the_held_reference_by_name() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let player = rt.player();
    rt.add_item(player, item, 2);
    // Not in this inventory: nothing happens.
    remove(&mut rt, player, made, Value::None);
    assert_eq!(rt.item_count(player, item), 2);
    assert_eq!(rt.item_count(gid(CHEST), item), 1);
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    moves(&mut rt);
    // To another container: itself.
    remove(&mut rt, player, made, object(gid(GUARD)));
    assert_eq!(rt.item_count(player, item), 2);
    assert_eq!(rt.item_count(gid(GUARD), item), 2);
    assert_eq!(moves(&mut rt), 1);
    // Without one: gone for good, one of them, and it was told nothing.
    remove(&mut rt, gid(GUARD), made, Value::None);
    assert_eq!(rt.item_count(gid(GUARD), item), 1);
    assert_eq!(moves(&mut rt), 0, "destroyed: no OnContainerChanged");
    assert!(!rt.is_held(made));
    assert!(is_disabled(&mut rt, made));
    assert_eq!(rt.alias_ref(gid(QUEST), 1), Some(made));
    assert_ne!(rt.drop_item(gid(GUARD), item, 1), Some(made));
}

fn is_disabled(rt: &mut Runtime, r: sky_loadorder::GlobalFormId) -> bool {
    let who = ObjRef::new(form_handle(r), "ObjectReference");
    matches!(call(rt, who, "IsDisabled", vec![]), Value::Bool(true))
}

/// CK wiki "DropObject - ObjectReference", notes: `MoveTo` pulls a reference
/// out of an inventory. "Using the Vanilla Courier": disabling one does not work.
#[test]
fn a_script_moves_disables_and_deletes_a_held_reference() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let other = rt.alias_ref(gid(QUEST), 3).expect("filled");
    on(&mut rt, made, "Disable", vec![false.into()]);
    assert_eq!(rt.item_count(gid(CHEST), item), 1);
    let player = rt.player();
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    assert_eq!(rt.drop_item(player, item, 1), Some(made));
    assert!(rt.pick_up(made, player).is_some());
    moves(&mut rt);
    let args = vec![
        object(gid(GUARD)),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Float(0.0),
        true.into(),
    ];
    on(&mut rt, made, "MoveTo", args);
    assert_eq!(rt.item_count(player, item), 0);
    assert!(!rt.is_held(made) && !is_disabled(&mut rt, made));
    assert_eq!(rt.loose_item(made).expect("lies there").base, item);
    assert_eq!(moves(&mut rt), 1);
    // `Delete` of the guard's: its count goes too.
    on(&mut rt, other, "Delete", vec![]);
    assert_eq!(rt.item_count(gid(GUARD), item), 0);
    assert!(!rt.is_held(other) && is_disabled(&mut rt, other));
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert!(!copy.is_held(made) && !copy.is_held(other));
    assert!(is_disabled(&mut copy, other));
    assert_eq!(copy.loose_item(made).expect("still there").base, item);
    assert_eq!(copy.item_count(player, item), 0);
}

#[test]
fn two_quest_references_dropped_in_one_stack_both_lie_down() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let other = rt.alias_ref(gid(QUEST), 3).expect("filled");
    let player = rt.player();
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    assert_eq!(rt.transfer(gid(GUARD), player, item, 1), 1);
    rt.add_item(player, item, 1);
    // Two of three: one item is left, for one of the references.
    assert_eq!(rt.drop_item(player, item, 2), Some(made));
    assert!(!rt.is_held(made) && rt.is_held(other));
    assert_eq!(rt.stack_size(made), 2);
    assert!(rt.pick_up(made, player).is_some());
    // All of them: each reference lies there, three items between them.
    assert_eq!(rt.drop_item(player, item, 3), Some(made));
    assert!(!rt.is_held(other));
    assert_eq!(rt.stack_size(made), 2);
    assert_eq!(rt.stack_size(other), 1);
    assert_eq!(rt.loose_item(other).expect("lies there").base, item);
    assert!(rt.pick_up(made, player).is_some() && rt.pick_up(other, player).is_some());
    assert_eq!(rt.item_count(player, item), 3);
}

#[test]
fn a_spent_item_does_not_come_back_when_its_holder_is_deleted() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let holder = rt.place_at(gid(GUARD_BASE), gid(GUARD), 1).expect("placed");
    assert_eq!(rt.transfer(gid(CHEST), holder, item, 1), 1);
    assert_eq!(rt.remove_item(holder, item, 1), 1);
    assert!(rt.delete_reference(holder));
    assert!(is_disabled(&mut rt, made), "gone with what spent it");
}

/// CK wiki "Quest Alias Tab": the reference is disabled when it is
/// created; "Using the Vanilla Courier": not one in an inventory.
#[test]
fn an_initially_disabled_alias_makes_its_reference_disabled() {
    let (mut rt, _) = booted();
    assert!(rt.start_quest(gid(LATER)));
    let at = rt.alias_ref(gid(LATER), 1).expect("filled");
    let inside = rt.alias_ref(gid(LATER), 2).expect("filled");
    assert!(is_disabled(&mut rt, at));
    assert!(rt.is_held(inside));
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert!(is_disabled(&mut copy, at), "still waiting after a load");
    on(&mut copy, at, "Enable", vec![false.into()]);
    assert!(!is_disabled(&mut copy, at));
    // The one inside was never disabled: it lies there if its holder goes.
    let player = copy.player();
    let item = gid(ITEM);
    assert_eq!(copy.transfer(gid(CHEST), player, item, 2), 2);
    assert!(copy.drop_item(player, item, 2).is_some());
    assert!(!copy.is_held(inside));
    assert!(!is_disabled(&mut copy, inside));
    let holder = rt.place_at(gid(GUARD_BASE), gid(GUARD), 1).expect("placed");
    assert_eq!(rt.transfer(gid(CHEST), holder, item, 2), 2);
    assert!(rt.delete_reference(holder));
    assert!(!is_disabled(&mut rt, inside));
}

fn move_to(rt: &mut Runtime, what: sky_loadorder::GlobalFormId) {
    let args = vec![
        object(gid(GUARD)),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Float(0.0),
        true.into(),
    ];
    on(rt, what, "MoveTo", args);
}

#[test]
fn a_spent_item_is_not_brought_back_by_a_move() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    assert_eq!(rt.remove_item(gid(CHEST), item, 1), 1);
    move_to(&mut rt, made);
    assert!(!rt.is_held(made));
    assert!(is_disabled(&mut rt, made), "gone for good");
}

#[test]
fn a_deleted_holder_puts_down_only_what_it_still_has() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let other = rt.alias_ref(gid(QUEST), 3).expect("filled");
    let holder = rt.place_at(gid(GUARD_BASE), gid(GUARD), 1).expect("placed");
    assert_eq!(rt.transfer(gid(CHEST), holder, item, 1), 1);
    assert_eq!(rt.transfer(gid(GUARD), holder, item, 1), 1);
    assert_eq!(rt.remove_item(holder, item, 1), 1);
    assert!(rt.delete_reference(holder));
    let lying = [made, other].map(|r| !is_disabled(&mut rt, r));
    assert_eq!(
        lying.iter().filter(|&&l| l).count(),
        1,
        "one item, one lies"
    );
}

/// TODO(unverified): no page says `MoveToMyEditorLocation` leaves an
/// inventory; this pins that it does, as `MoveTo`. One made at play has no
/// place of its record's, and stays held.
#[test]
fn a_move_to_the_editor_location_takes_a_held_reference_out() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let player = rt.player();
    assert!(rt.pick_up(gid(PLACED), player).is_some());
    on(&mut rt, gid(PLACED), "MoveToMyEditorLocation", vec![]);
    assert!(!rt.is_held(gid(PLACED)));
    assert_eq!(rt.item_count(player, item), 0);
    assert_eq!(rt.loose_item(gid(PLACED)).expect("home").base, item);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    on(&mut rt, made, "MoveToMyEditorLocation", vec![]);
    assert!(rt.is_held(made));
}

fn counts(
    rt: &mut Runtime,
    holder: sky_loadorder::GlobalFormId,
    r: sky_loadorder::GlobalFormId,
) -> i32 {
    let who = ObjRef::new(form_handle(holder), "ObjectReference");
    match call(rt, who, "GetItemCount", vec![object(r)]) {
        Value::Int(n) => n,
        other => panic!("{other:?}"),
    }
}

/// CK wiki "GetItemCount - ObjectReference": a reference is looked for as
/// that very one.
#[test]
fn a_script_counts_the_reference_in_whoever_holds_it() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let player = rt.player();
    // Two plain ones beside it are not it.
    rt.add_item(player, item, 2);
    assert_eq!(counts(&mut rt, gid(CHEST), made), 1);
    assert_eq!(counts(&mut rt, player, made), 0);
    assert_eq!(rt.transfer(gid(CHEST), player, item, 1), 1);
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert_eq!(counts(&mut copy, player, made), 1);
    assert_eq!(counts(&mut copy, gid(CHEST), made), 0);
    // Lying in the world it is in no one's.
    assert_eq!(rt.drop_item(player, item, 1), Some(made));
    assert_eq!(counts(&mut rt, player, made), 0);
}

/// One taken and then spent is not counted, though no quest names it.
#[test]
fn a_spent_reference_is_not_counted() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let player = rt.player();
    let plain = rt.place_at(item, gid(GUARD), 1).expect("placed");
    assert!(rt.pick_up(plain, player).is_some());
    assert_eq!(counts(&mut rt, player, plain), 1);
    assert_eq!(rt.remove_item(player, item, 1), 1);
    assert_eq!(counts(&mut rt, player, plain), 0);
}

/// What is the copy's own goes with the reference moved by name: its
/// stolen mark and used charge; the loser no longer has it equipped.
#[test]
fn the_copy_s_marks_go_with_the_reference_moved_by_name() {
    let (mut rt, _) = booted();
    let item = gid(ITEM);
    let made = rt.alias_ref(gid(QUEST), 1).expect("filled");
    let player = rt.player();
    assert_eq!(rt.transfer_stolen(gid(CHEST), player, item, 1), 1);
    assert!(rt.set_equipped(player, item, true));
    assert!(rt.use_charge(player, item, 100.0, 30.0));
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert_eq!(counts(&mut copy, player, made), 1);
    remove(&mut copy, player, made, object(gid(GUARD)));
    assert_eq!(counts(&mut copy, gid(GUARD), made), 1);
    assert_eq!(copy.weapon_charge(gid(GUARD), item, 100.0), 70.0);
    assert_eq!(copy.inventory(gid(GUARD)).stolen.get(&item), Some(&1));
    assert!(copy.inventory(player).equipped.is_empty());
    assert_eq!(copy.item_count(player, item), 0);
}

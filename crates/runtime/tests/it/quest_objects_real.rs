//! Quest objects over the game's data (#514). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it quest_objects_real:: -- --ignored --nocapture`.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::call;
use crate::stage_items_real::{frames, game};

const MS13: GlobalFormId = GlobalFormId(0x0003_9645);
const CRIME_WHITERUN: GlobalFormId = GlobalFormId(0x0002_67EA);

fn stop(rt: &mut sky_runtime::Runtime, quest: GlobalFormId) {
    let quest = ObjRef::new(form_handle(quest), "Quest");
    call(rt, quest, "Stop", vec![]);
    frames(rt);
}

#[test]
#[ignore]
fn the_golden_claw_stays_with_the_player_while_ms13_holds_it() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.quest(MS13).is_some_and(|q| q.running), "started");
    let arvel = rt.alias_ref(MS13, 1).expect("Arvel");
    let claw = rt.alias_ref(MS13, 11).expect("the claw");
    let form = rt.base_of(claw).expect("its base");
    assert_eq!(rt.inventory(arvel).quest.get(&form), Some(&1));
    let player = rt.player();
    assert_eq!(rt.transfer(arvel, player, form, 1), 1, "from his pocket");
    assert_eq!(rt.inventory(player).quest.get(&form), Some(&1));
    assert_eq!(rt.player_may_part(form, 1, None), 0);
    // A jail takes his things and not the claw.
    let gold = GlobalFormId(0xF);
    rt.add_item(player, gold, 10);
    let apple = GlobalFormId(0x0006_4B2F);
    rt.add_item(player, apple, 1);
    rt.send_player_to_jail(CRIME_WHITERUN, true, true);
    frames(&mut rt);
    assert!(rt.sentence().is_some());
    assert_eq!(rt.item_count(player, apple), 0, "taken");
    assert_eq!(rt.item_count(player, form), 1);
    stop(&mut rt, MS13);
    assert!(rt.inventory(player).quest.is_empty(), "the quest's no more");
    assert_eq!(rt.player_may_part(form, 1, None), 1);
}

/// `FreeformDushnikhYalA` alias 8 makes an iron sword in Gharol.
#[test]
#[ignore]
fn an_iron_sword_a_quest_makes_its_object_is_kept_among_others() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    let quest = GlobalFormId(0x0009_976E);
    let iron = GlobalFormId(0x0001_2EB7);
    let player = rt.player();
    rt.add_item(player, iron, 2);
    assert_eq!(rt.player_may_part(iron, 9, None), 2, "plain ones");
    assert!(rt.start_quest(quest));
    frames(&mut rt);
    let sword = rt.alias_ref(quest, 8).expect("made");
    let me = ObjRef::new(form_handle(player), "ObjectReference");
    let thing = Value::Object(ObjRef::new(form_handle(sword), "ObjectReference"));
    call(&mut rt, me, "AddItem", vec![thing]);
    assert_eq!(rt.item_count(player, iron), 3);
    assert_eq!(rt.player_may_part(iron, 9, None), 2);
    assert_ne!(rt.drop_item(player, iron, 2), Some(sword));
    assert!(rt.is_held(sword));
    assert_eq!(rt.player_may_part(iron, 1, None), 0);
    stop(&mut rt, quest);
    assert_eq!(rt.player_may_part(iron, 1, None), 1);
}

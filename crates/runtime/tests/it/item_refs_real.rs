//! Items a quest names by reference, over the game's data (#516). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it item_refs_real:: -- --ignored --nocapture`.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use crate::common::call;
use crate::stage_items_real::{frames, game};

const MQ103: GlobalFormId = GlobalFormId(0x000D_0800);
const MQ105: GlobalFormId = GlobalFormId(0x0002_42BA);
const DA07: GlobalFormId = GlobalFormId(0x0002_40B8);

fn counted(rt: &mut Runtime, r: GlobalFormId) -> i32 {
    let who = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    let what = Value::Object(ObjRef::new(form_handle(r), "ObjectReference"));
    match call(rt, who, "GetItemCount", vec![what]) {
        Value::Int(n) => n,
        other => panic!("{other:?}"),
    }
}

/// The player has what the alias `alias` of `quest` made in a holder.
fn taken(rt: &mut Runtime, quest: GlobalFormId, alias: u32, holder: u32) -> GlobalFormId {
    let item = rt.alias_ref(quest, alias).expect("made");
    let holder = rt.alias_ref(quest, holder).expect("who has it");
    let base = rt.base_of(item).expect("base");
    let player = rt.player();
    assert_eq!(counted(rt, item), 0);
    assert_eq!(rt.transfer(holder, player, base, 1), 1);
    item
}

fn set(rt: &mut Runtime, quest: GlobalFormId, stage: i32) {
    assert!(rt.set_stage(quest, stage), "{quest:?} {stage}");
    frames(rt);
}

#[test]
#[ignore]
fn the_dragonstone_handed_to_farengar_leaves_the_pack() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ103));
    frames(&mut rt);
    let stone = taken(&mut rt, MQ103, 18, 52);
    assert_eq!(counted(&mut rt, stone), 1);
    set(&mut rt, MQ103, 190);
    assert_eq!(counted(&mut rt, stone), 0);
}

/// Stage 220 gives the player the horn by reference, 240 takes it back.
#[test]
#[ignore]
fn the_horn_is_given_and_handed_over_by_reference() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ105));
    frames(&mut rt);
    let horn = rt.alias_ref(MQ105, 47).expect("made");
    set(&mut rt, MQ105, 220);
    assert_eq!(counted(&mut rt, horn), 1);
    set(&mut rt, MQ105, 240);
    assert_eq!(counted(&mut rt, horn), 0);
}

/// `DA07` asks for each piece of the razor by reference before it goes on.
#[test]
#[ignore]
fn a_piece_of_the_razor_is_counted_by_reference() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(DA07));
    frames(&mut rt);
    let pommel = taken(&mut rt, DA07, 31, 4);
    assert_eq!(counted(&mut rt, pommel), 1);
}

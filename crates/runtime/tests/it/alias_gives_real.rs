//! What aliases give over the game's data (#514). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it alias_gives_real:: -- --ignored --nocapture`.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::call;
use crate::stage_items_real::{MQ101, MQ104, frames, game};

/// `MQ101KeepDoorKey`, which the captain in the keep is given.
const KEEP_KEY: GlobalFormId = GlobalFormId(0x000B_5178);
/// The list the Jarl's axe of `MQ104` alias 59 is rolled from.
const AXE_LIST: GlobalFormId = GlobalFormId(0x000F_8A49);

#[test]
#[ignore]
fn the_captain_has_the_keep_key_and_his_body_gives_it() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ101));
    frames(&mut rt);
    let captain = rt.alias_ref(MQ101, 173).expect("the captain");
    assert_eq!(rt.item_count(captain, KEEP_KEY), 1);
    let player = rt.player();
    for item in [0x0003_CA00, 0x0003_C9FE, 0x0010_E039] {
        let n = rt.item_count(player, GlobalFormId(item));
        eprintln!("player: {n} of {item:08X}");
        assert!(n <= 1, "{item:08X} twice");
    }
    let mut copy = game().expect("same data").0;
    copy.restore(&rt.snapshot());
    assert_eq!(copy.item_count(captain, KEEP_KEY), 1, "not twice");
    copy.kill(captain, None);
    assert_eq!(copy.transfer(captain, player, KEEP_KEY, 9), 1);
}

#[test]
#[ignore]
fn the_jarls_axe_is_an_axe() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.start_quest(MQ104));
    frames(&mut rt);
    let axe = rt.alias_ref(MQ104, 59).expect("made");
    let base = rt.base_of(axe).expect("base");
    eprintln!("axe: {base:?}");
    assert_ne!(base, AXE_LIST, "rolled");
    assert!(rt.item_info(base).is_some(), "an item");
}

/// `DialogueFollower`, whose alias 0 gives `FollowerHuntingBow` and twelve
/// `FollowerIronArrow`, neither playable.
#[test]
#[ignore]
fn a_hired_follower_has_the_hunting_bow_and_arrows() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    let [quest, lydia, bow, arrow] =
        [0x0007_50BA, 0x000A_2C94, 0x0010_E2DD, 0x0010_E2DE].map(GlobalFormId);
    assert!(rt.start_quest(quest));
    frames(&mut rt);
    let quest = ObjRef::new(form_handle(quest), "Quest");
    let Value::Object(alias) = call(&mut rt, quest, "GetAlias", vec![Value::Int(0)]) else {
        panic!("no alias");
    };
    let her = ObjRef::new(form_handle(lydia), "Actor");
    call(&mut rt, alias, "ForceRefTo", vec![Value::Object(her)]);
    assert_eq!(rt.item_count(lydia, bow), 1);
    assert_eq!(rt.item_count(lydia, arrow), 12);
}

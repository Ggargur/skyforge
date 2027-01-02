//! Conversations and moves of the player that the first bug hunt found
//! broken (#661).

use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

use super::common::Headless;
use super::common::real::{Place, start};

const UTHGERD: GlobalFormId = GlobalFormId(0x0009_1918);
/// Ulfberth War-Bear, in Warmaidens.
const ULFBERTH: GlobalFormId = GlobalFormId(0x000D_15B0);
/// A reference in Dragonsreach: Irileth.
const IRILETH: GlobalFormId = GlobalFormId(0x0001_A67F);

fn mare() -> Option<Headless> {
    let mut r = start(Place::Cell("WhiterunBanneredMare"), |c| c.ui.on = true)?;
    r.console("tgm");
    r.wait(120);
    Some(r)
}

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

/// The script's `Game.GetPlayer().MoveTo(to, x)`.
fn move_to(rt: &mut Runtime, to: GlobalFormId, x: f32) {
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let player = rt.player();
    let args = vec![
        Value::Object(object(to)),
        Value::Float(x),
        Value::Float(0.0),
        Value::Float(50.0),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(object(player), "MoveTo", args);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_talk_ends_when_the_speaker_is_drawn_into_a_fight() {
    let Some(mut r) = mare() else { return };
    assert!(r.session.talk_to(UTHGERD));
    r.wait(30);
    assert!(r.session.menu_open());
    let rt = rt(&mut r);
    let me = rt.player();
    rt.set_combat_target(UTHGERD, Some(me));
    r.until("the menu shut", 20, |s, _| !s.menu_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_talk_a_script_opens_from_afar_stays() {
    let Some(mut r) = mare() else { return };
    move_to(rt(&mut r), UTHGERD, 700.0);
    r.wait(60);
    let at = rt(&mut r).position(UTHGERD).expect("placed");
    assert!(r.feet().truncate().distance(glam::Vec2::new(at[0], at[1])) > 500.0);
    // `talk_to` would stand him by the speaker: a script's `Activate`.
    let me = rt(&mut r).player();
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![Value::Object(object(me)), Value::Bool(false)];
    rt(&mut r)
        .vm_mut()
        .call_method(object(UTHGERD), "Activate", args);
    r.until("the dialogue menu", 10, |s, _| s.menu_open());
    r.wait(20);
    assert!(r.session.menu_open(), "closed before a word");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_second_move_asked_while_the_first_loads_is_made() {
    let Some(mut r) = mare() else { return };
    move_to(rt(&mut r), IRILETH, 100.0);
    r.wait(1);
    move_to(rt(&mut r), ULFBERTH, 100.0);
    let shop = r.session.world().interior_id("WhiterunWarmaidens");
    let shop = SpaceKey::Interior(shop.expect("the shop"));
    r.until("the shop", 120, |s, _| s.space() == shop && s.stands());
}

/// Delphine's and Orgnar's talk in the Sleeping Giant, whose last line
/// (`000BCAF3`, not Say Once) sets stage 20 when it ends.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_mid_scene_leaves_a_repeatable_line_to_end_after_the_load() {
    const SCENE: GlobalFormId = GlobalFormId(0x000B_CF05);
    const LAST: GlobalFormId = GlobalFormId(0x000B_CAF3);
    const QUEST: GlobalFormId = GlobalFormId(0x0004_5486);
    let place = Place::Cell("RiverwoodSleepingGiantInn");
    let Some(mut r) = start(place, |_| {}) else {
        return;
    };
    r.console("tgm");
    r.wait(120);
    let stage = |r: &mut Headless| r.console("getstage DialogueRiverwood_Revised");
    let scene = ObjRef::new(form_handle(SCENE), "Scene");
    rt(&mut r).vm_mut().call_method(scene, "ForceStart", vec![]);
    r.until("the last line", 180, |s, _| {
        s.runtime().is_some_and(|rt| rt.dialogue_said(LAST))
    });
    r.quicksave();
    // (10 is the scene's own phase fragment.)
    assert_eq!(stage(&mut r), "GetStage >> 10", "run ahead of the load");
    r.quickload();
    r.until("its end fragment", 120, |s, _| {
        s.runtime_mut()
            .and_then(|rt| rt.quest(QUEST).map(|q| q.stage))
            == Some(20)
    });
}

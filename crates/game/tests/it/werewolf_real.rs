//! Beast form on the game's own scripts: the change, feeding on a body and
//! the way back when the time is up.
//! Needs SKYRIM_DATA.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::real::{Place, start};

/// `WerewolfChange`, the "Beast Form" power's spell.
const CHANGE: GlobalFormId = GlobalFormId(0x0009_2C48);
const BEAST: GlobalFormId = GlobalFormId(0x000C_DD84);
/// `ArmorIronCuirass`.
const CUIRASS: GlobalFormId = GlobalFormId(0x0001_2E49);
/// `CurweDeadRef`, a body, disabled until a quest wants her.
const BODY: GlobalFormId = GlobalFormId(0x0007_F42C);

#[test]
#[ignore]
fn the_player_turns_werewolf_and_back() {
    let Some(mut r) = start(Place::Cell("LoreiusFarmhouse"), |_| {}) else {
        return;
    };
    r.wait(60);
    for line in ["player.additem 00012e49 1", "player.equipitem 00012e49"] {
        eprintln!("{line}: {}", r.console(line));
    }
    r.wait(60);
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    let own = rt.actor_race(player).expect("a race");
    assert!(rt.inventory(player).equipped.contains(&CUIRASS));
    // The first cast is the Underforge's, which its quest plays out.
    for seconds in [2, 30] {
        let rt = r.session.runtime_mut().expect("runtime");
        let this = ObjRef::new(form_handle(CHANGE), "Spell");
        let on = Value::Object(ObjRef::new(form_handle(player), "Actor"));
        rt.vm_mut().call_method(this, "Cast", vec![on.clone(), on]);
        r.wait(seconds * 60);
    }
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.actor_race(player), Some(BEAST));
    assert!(rt.beast_form() && rt.hands_only());
    assert!(!rt.inventory(player).equipped.contains(&CUIRASS));
    // Feeding: the perk's choice on a body, once.
    r.console("prid 0007f42c");
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_disabled(BODY, false);
    r.wait(120);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(!rt.activation_filtered(BODY));
    rt.activate_by_player(BODY);
    let mut fed = false;
    for _ in 0..60 {
        r.wait(2);
        let g = r
            .session
            .ai()
            .and_then(|a| a.driver.player_graph())
            .expect("graph");
        fed |= g.animator().states().iter().any(|s| s == "WWFeeding");
    }
    assert!(fed, "no feeding animation");
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.activation_filtered(BODY), "eaten once");
    // The time runs out by the quest's own updates: 150 seconds, and 30
    // for the body.
    r.wait(220 * 60);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.actor_race(player), Some(own));
    assert!(!rt.beast_form());
    assert!(rt.inventory(player).equipped.contains(&CUIRASS));
}

/// A vampire is the same person: the face stays, a beast form gives the
/// clothes back to the vampire, and the cure dresses nobody.
#[test]
#[ignore]
fn a_vampire_keeps_face_and_clothes() {
    const VAMPIRE: GlobalFormId = GlobalFormId(0x0008_8794);
    const NORD: GlobalFormId = GlobalFormId(0x0001_3746);
    let Some(mut r) = start(Place::Cell("LoreiusFarmhouse"), |_| {}) else {
        return;
    };
    r.console("player.additem 00012e49 1");
    r.console("player.equipitem 00012e49");
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_player_weight(70);
    let (player, body) = (rt.player(), (rt.chosen_look(), rt.player_features()));
    assert_ne!(body.1, Default::default());
    // Dressed or not, then the race: is the cuirass on, the body the own?
    let mut turn = |dressed, race| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_equipped(player, CUIRASS, dressed);
        let this = ObjRef::new(form_handle(player), "Actor");
        let to = Value::Object(ObjRef::new(form_handle(race), "Race"));
        rt.vm_mut().call_method(this, "SetRace", vec![to]);
        r.wait(10);
        let rt = r.session.runtime_mut().expect("runtime");
        assert_eq!(rt.actor_race(player), Some(race));
        let worn = rt.inventory(player).equipped.contains(&CUIRASS);
        (worn, (rt.chosen_look(), rt.player_features()) == body)
    };
    assert_eq!(turn(true, VAMPIRE), (true, true));
    assert_eq!(turn(false, NORD), (false, true), "the cure dresses nobody");
    assert_eq!(turn(true, VAMPIRE), (true, true));
    assert!(!turn(true, BEAST).1, "the beast's own body");
    assert_eq!(turn(false, VAMPIRE), (true, true), "dressed again");
}

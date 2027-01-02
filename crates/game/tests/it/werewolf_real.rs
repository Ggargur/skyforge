//! Beast form on the game's own scripts: the change and the way back.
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

#[test]
#[ignore]
fn the_player_turns_werewolf_and_back() {
    let Some(mut r) = start(Place::Cell("LoreiusFarmhouse"), |_| {}) else {
        return;
    };
    r.wait(60);
    for line in [
        "player.additem 00012e49 1",
        "player.equipitem 00012e49",
    ] {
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
    assert!(rt.beast_form());
    assert!(!rt.inventory(player).equipped.contains(&CUIRASS));
    let line = "setstage PlayerWerewolfQuest 100";
    eprintln!("{line}: {}", r.console(line));
    r.wait(20 * 60);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.actor_race(player), Some(own));
    assert!(!rt.beast_form());
    assert!(rt.inventory(player).equipped.contains(&CUIRASS));
}

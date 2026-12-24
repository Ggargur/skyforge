//! The waits on the player's graphs, as in Dragonborn's first boat ride:
//! `DLC2DialogueRRQuestScript.FirstTimeTravel` forces first person, plays
//! `IdleDLC02BoatRide` on the player, waits seven seconds and then waits
//! for `BoatRideFadeOut`, which only the first person graph raises.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it boat_ride_real::
//! -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::combat::Difficulty;
use sky_papyrus::{Handle, ObjRef, Value};

use crate::live_real::data_dir;
use crate::traps_real::Walker;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_boat_ride_s_fade_out_ends_the_wait_on_the_player() {
    let Some(data) = data_dir() else { return };
    let at = Vec3::new(5050.0, -900.0, -760.0);
    let mut w = Walker::cell(
        &data,
        "BleakFallsBarrow01",
        at,
        270.0,
        60,
        Difficulty::Adept,
    );
    w.run(3.0);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = ObjRef::new(Handle(rt.player().0), "Actor");
    rt.vm_mut().call_method(
        me.clone(),
        "PlayAnimation",
        vec!["IdleDLC02BoatRide".into()],
    );
    w.run(7.0);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let wait = rt
        .vm_mut()
        .call_method(me, "WaitForAnimationEvent", vec!["BoatRideFadeOut".into()]);
    let mut seconds = 0.0;
    let result = loop {
        w.run(0.5);
        seconds += 0.5;
        let rt = w.r.session.runtime_mut().expect("scripts");
        let result = rt.vm_mut().take_result(wait);
        if result.is_some() || seconds >= 30.0 {
            break result;
        }
    };
    eprintln!("after {seconds} s: {result:?}");
    assert!(matches!(result, Some(Value::Bool(true))), "{result:?}");
    // It was waited for, not answered at once.
    assert!(seconds > 0.5);
}

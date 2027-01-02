//! Actors that come up and talk (issue #514), on the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it force_greet_real:: -- --ignored --nocapture
//! ```

use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The guard at Whiterun's gate (`GuardWhiterunImperialGate1REF`).
fn gate_guard() -> GlobalFormId {
    GlobalFormId::new(0, 0x0D_C9E4)
}
/// Outside the gate, at the mark his package waits by.
const GATE: Vec3 = Vec3::new(19138.0, -7147.0, -3550.0);

/// On the road, west of the gate.
const ROAD: Vec3 = Vec3::new(17500.0, -7000.0, -3600.0);

fn with(r: &Headless) -> Option<GlobalFormId> {
    r.session.runtime().and_then(|rt| rt.dialogue_with())
}

/// A new game at `feet`, with menus, and voices that end.
fn from(feet: Vec3) -> Option<Headless> {
    start(Place::Spot("Tamriel", feet), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    })
}

/// Leaves whatever menu is up: the talk, and any message box.
fn close_menus(r: &mut Headless) {
    for _ in 0..60 {
        r.wait(60);
        if !r.session.menu_open() {
            return;
        }
        let asks = r.session.ui_mut().expect("ui").message_open();
        r.tap(if asks { KeyCode::Enter } else { KeyCode::Tab });
    }
    panic!("a menu stays open");
}

/// Steps for `frames`, telling who started to talk to the player.
fn who_talks(r: &mut Headless, frames: usize) -> Option<GlobalFormId> {
    for _ in 0..frames {
        r.step(&Default::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
        if let Some(who) = with(r) {
            return Some(who);
        }
    }
    None
}

/// "Halt! City's closed": the guard comes from his post, opens the talk,
/// and once the player has left it does not do it again, in this game or
/// in one loaded from it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_guard_at_whiterun_s_gate_stops_the_player_once() {
    let Some(mut r) = from(GATE) else {
        return;
    };
    let mut came = false;
    r.until("the guard's talk", 90, |s, _| {
        came |= s.greeter() == Some(gate_guard());
        s.runtime()
            .is_some_and(|rt| rt.dialogue_with() == Some(gate_guard()))
    });
    assert!(came, "he walked up first");
    // The line, then out of the menu.
    close_menus(&mut r);
    assert_eq!(who_talks(&mut r, 600), None, "he had his say");
    assert_eq!(r.session.greeter(), None);

    // Out in the wild the game asks about Survival Mode.
    close_menus(&mut r);
    r.quicksave();
    r.quickload();
    assert_eq!(who_talks(&mut r, 600), None, "nor after a load");
}

/// A load while he is on his way or talking starts over: he asks again
/// from what runs.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_while_the_guard_comes_has_him_come_again() {
    // From the road, so that he has some way to come.
    let Some(mut r) = from(ROAD) else {
        return;
    };
    r.until("the guard on his way", 90, |s, _| {
        s.greeter() == Some(gate_guard())
    });
    r.quicksave();
    // The question about Survival Mode would take the F9.
    close_menus(&mut r);
    r.quickload();
    assert_eq!(with(&r), None);
    r.until_talked_to(gate_guard());
}

/// Nobody is stopped in Riverwood or in Whiterun's streets at the start
/// of a game, whatever packages the townsfolk carry.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn nobody_stops_the_player_in_riverwood_or_in_whiterun_at_the_start() {
    // Riverwood's street, and Whiterun's inside the gate.
    let places = [
        ("Tamriel", Vec3::new(21941.0, -44792.0, -100.0)),
        ("WhiterunWorld", Vec3::new(26747.0, 1606.0, -1430.0)),
    ];
    for (world, at) in places {
        let Some(mut r) = start(Place::Spot(world, at), |c| c.ui.on = true) else {
            return;
        };
        for _ in 0..900 {
            r.step(&Default::default());
            std::thread::sleep(std::time::Duration::from_millis(2));
            assert_eq!(with(&r), None, "{world}");
            assert_eq!(r.session.greeter(), None, "{world}");
        }
    }
}

/// Where `actor` stands.
fn position(r: &Headless, actor: GlobalFormId) -> Vec3 {
    let rt = r.session.runtime().expect("runtime");
    Vec3::from(rt.position(actor).expect("placed"))
}

/// Steps until `who` talks to the player, `look` seeing every frame;
/// message boxes are answered on the way.
fn every_frame_until_talk(r: &mut Headless, who: GlobalFormId, mut look: impl FnMut(&Headless)) {
    let end = Instant::now() + Duration::from_secs(150);
    while with(r) != Some(who) {
        assert!(Instant::now() < end, "timed out waiting for {who:?}");
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
        look(r);
        if r.session.ui_mut().is_some_and(|u| u.message_open()) {
            r.wait(30);
            r.tap(KeyCode::Enter);
        }
    }
}

/// The guard at Riften's north gate leans on the wall
/// (`ForceGreetFromSitting`): he stops the player from there, and neither
/// walks up nor leaves it once he has had his say.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_guard_at_riften_s_north_gate_speaks_from_his_wall() {
    let guard = GlobalFormId::new(0, 0x0E_66FB);
    // `RiftenGuardGreetNorthGate`, the marker his package names.
    let wall = Vec3::new(174_164.0, -91_796.8, 11_129.1);
    let Some(mut r) = from(Vec3::new(174_150.0, -91_530.0, 11_140.0)) else {
        return;
    };
    let mut off = 0.0f32;
    every_frame_until_talk(&mut r, guard, |r| {
        off = off.max(position(r, guard).distance(wall));
    });
    assert!(off < 48.0, "he did not walk up: {off}");
    let player = r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT;
    assert!(position(&r, guard).distance(player) > 210.0);
    close_menus(&mut r);
    assert_eq!(who_talks(&mut r, 300), None, "he had his say");
    let off = position(&r, guard).distance(wall);
    assert!(off < 48.0, "he stays there: {off}");
}

/// Puts the player `by` from `marker` (`ObjectReference.MoveTo`).
fn move_player(r: &mut Headless, marker: GlobalFormId, by: Vec3) {
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let player = rt.player();
    let mut args = vec![Value::Object(object(marker))];
    args.extend(by.to_array().map(Value::Float));
    rt.vm_mut().call_method(object(player), "MoveTo", args);
    rt.run_ops(1_000_000);
}

/// Arngeir waits in his council chair (`ForceGreetWaitSitting`): he gets up
/// and walks to the player, and is never put back into it on the way.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn arngeir_walks_from_his_chair_to_the_player() {
    let mq306 = GlobalFormId::new(0, 0x04_6EF3);
    let arngeir = GlobalFormId::new(0, 0x08_86B3);
    // `MQ302ArngeirCouncilChair`: the player is in the trigger within 500.
    let chair = GlobalFormId::new(0, 0x02_7E83);
    let Some(mut r) = start(Place::Cell("HighHrothgar"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    // Far from the chair until he sits.
    move_player(&mut r, chair, Vec3::new(-1500.0, 0.0, 0.0));
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.start_quest(mq306));
    r.until("Arngeir in his chair", 150, |s, _| {
        let actor = s.ai().and_then(|a| a.driver.ai.actor(arngeir));
        actor.is_some_and(|a| a.using().is_some())
    });
    move_player(&mut r, chair, Vec3::new(-400.0, 0.0, 0.0));
    let mut at = position(&r, arngeir);
    let seat = at;
    let (mut longest, mut away) = (0.0f32, 0.0f32);
    every_frame_until_talk(&mut r, arngeir, |r| {
        let now = position(r, arngeir);
        longest = longest.max(now.distance(at));
        away = away.max(now.distance(seat));
        at = now;
    });
    assert!(away > 150.0, "he walked up: {away}");
    assert!(longest < 100.0, "a step of {longest}");
}

/// At High Hrothgar the Greybeards' scene is on, waiting for the talk
/// Arngeir's greeting opens: a scene with nothing for him to do does not
/// keep him from it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn arngeir_greets_the_player_while_his_scene_waits() {
    let arngeir = GlobalFormId::new(0, 0x08_86B3);
    let Some(mut r) = start(Place::Cell("HighHrothgar"), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    // The climb done and the door passed.
    // (20 is set by the trigger at the door, where the player starts.)
    for stage in [5, 10, 15] {
        r.console(&format!("setstage MQ105 {stage}"));
        r.wait(30);
    }
    // By the mark his package has him wait at (`MQ105ArngeirMarker1a`): he
    // may be there already, and comes to a player within 750 of him.
    r.console("player.moveto 000649BE 0 -350 0");
    r.until_talked_to(arngeir);
}

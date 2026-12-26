//! Actors that come up and talk (issue #514), on the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it force_greet_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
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

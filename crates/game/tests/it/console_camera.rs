//! The console's later commands (#607): what #628 left, the free camera,
//! over the synthetic cell and (ignored) the game's data.

use crate::common;

use common::real::{self, Place};
use common::{Headless, boot};
use sky_world::testutil as fx;
use winit::keyboard::KeyCode;

fn ready() -> Headless {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.wait(2);
    r
}

fn refused(r: &mut Headless, line: &str, part: &str) {
    let said = r.session.console_checked(line).expect_err(line);
    assert!(said.contains(part), "{line}: {said}");
}

fn place(r: &mut Headless) -> String {
    let state = r.console("state");
    let place = state.lines().find(|l| l.starts_with("place"));
    place.expect("a place").to_owned()
}

#[test]
fn an_activation_waiting_is_dropped_when_he_dies_or_the_world_stops() {
    let door = format!("{:X}", fx::INN_CELLAR_DOOR);
    let through = |between: &dyn Fn(&mut Headless)| {
        let mut r = ready();
        r.console(&format!("{door}.unlock"));
        r.console(&format!("{door}.activate"));
        between(&mut r);
        r.wait(3);
        r.session.pause_world(false);
        // The fade is by the wall clock.
        let by = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < by && place(&mut r) == "place interior Inn" {
            r.wait(1);
        }
        place(&mut r) != "place interior Inn"
    };
    assert!(through(&|_| {}), "the door is a way out of the inn");
    assert!(!through(&|r| {
        r.console("player.kill");
    }));
    assert!(!through(&|r| r.session.pause_world(true)));

    let mut r = ready();
    r.session.pause_world(true);
    refused(&mut r, &format!("{door}.activate"), "not now");
    refused(&mut r, &format!("{door}.activate player 1"), "OnActivate");
}

#[test]
fn setangle_answers_what_he_looks_at() {
    let mut r = ready();
    assert_eq!(r.console("player.setangle x 30"), "angle x set to 30");
    let said = r.console("player.setangle x -1000");
    assert!(said.starts_with("angle x set to -8"), "{said}");
}

/// The days move the game-time clock with them forward, not back.
#[test]
fn days_set_forward_move_the_game_time_clock() {
    let mut r = ready();
    let hours = |r: &mut Headless| r.session.runtime_mut().expect("runtime").snapshot().clock_game;
    let before = hours(&mut r);
    r.console("set gamedayspassed to 31");
    let after = hours(&mut r);
    assert!(after - before > 30.0 * 24.0, "{before} {after}");
    r.console("set gamedayspassed to 1");
    assert_eq!(hours(&mut r), after);
}

/// Over the game's data: an ordinary global set from the console is in the
/// save.
#[test]
#[ignore = "needs the game's data"]
fn a_global_set_from_the_console_is_saved() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    // Nothing writes it during play (common's quickload marks it).
    let value = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        let id = rt.form_by_legacy_id(0x0002_1512).expect("the global");
        rt.global(id)
    };
    r.console("set RadiantTownDebug to 7");
    r.quicksave();
    r.console("set RadiantTownDebug to 2");
    r.tap(KeyCode::F9);
    r.until("the load", 60, |s, _| {
        let rt = s.runtime_mut().expect("runtime");
        let id = rt.form_by_legacy_id(0x0002_1512).expect("the global");
        rt.global(id) == Some(7.0)
    });
    r.wait(2);
    assert_eq!(value(&mut r), Some(7.0));
}

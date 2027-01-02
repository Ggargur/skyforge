//! The console's later commands (#607): what #628 left, the free camera,
//! over the synthetic cell and (ignored) the game's data.

use crate::common;

use common::real::{self, Place};
use common::{Headless, boot};
use sky_game::session::{Input, Pointer};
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
    let hours = |r: &mut Headless| {
        r.session
            .runtime_mut()
            .expect("runtime")
            .snapshot()
            .clock_game
    };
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

/// The free camera moves the picture and takes the movement keys and the
/// mouse; the player stays.
#[test]
fn the_camera_goes_where_it_is_put_and_the_player_stays() {
    let mut r = ready();
    let player = *r.session.camera();
    assert!(r.console("cam").contains("on the player"));
    let said = r.console("cam 10 20 300 90 30");
    assert!(
        said.contains("10.0 20.0 300.0, heading 90, pitch 30, not drawn"),
        "{said}"
    );
    let seen = r.step(&Input::default()).camera;
    assert_eq!(seen.position, glam::Vec3::new(10.0, 20.0, 300.0));
    assert!((seen.pitch + 30f32.to_radians()).abs() < 1e-4);
    assert!(r.console("state").contains("models in"));
    r.hold(KeyCode::KeyW, 10);
    r.step(&Input {
        pointer: vec![Pointer::Motion { dx: 40.0, dy: 0.0 }],
        ..Input::default()
    });
    let flown = r.step(&Input::default()).camera;
    assert!(flown.position.distance(seen.position) > 1.0);
    assert!(flown.yaw != seen.yaw);
    let now = *r.session.camera();
    // The inn has no floor, so he may settle; he does not walk.
    assert!(
        now.position.truncate().distance(player.position.truncate()) < 1.0,
        "{now:?} {player:?}"
    );
    assert_eq!((now.yaw, now.pitch), (player.yaw, player.pitch));
    r.console("tfc");
    assert!(!r.console("state").contains("camera free"));
    assert_eq!(r.step(&Input::default()).camera.position.x, now.position.x);
}

/// `tfc 1` stops the world; leaving the space puts the camera back and
/// starts it again. A load does too.
#[test]
fn a_stopped_world_waits_and_the_camera_does_not_follow_a_load_or_a_trip() {
    let mut r = ready();
    r.console("set timescale to 3600");
    r.console("tfc 1");
    assert!(r.session.world_paused());
    let hour = |r: &mut Headless| {
        let state = r.console("state");
        state
            .lines()
            .find(|l| l.starts_with("day"))
            .map(str::to_owned)
    };
    let still = hour(&mut r);
    r.wait(20);
    assert_eq!(hour(&mut r), still);
    r.console("tfc");
    r.wait(20);
    assert_ne!(hour(&mut r), still);

    r.quicksave();
    r.console("cam 1 2 3 0 0");
    r.console("tfc");
    r.console("tfc 1");
    r.tap(KeyCode::F9);
    r.until("the load", 60, |s, _| !s.world_paused());
    assert!(!r.console("state").contains("camera free"));

    for line in [
        "tfc 2",
        "cam 1 2 3",
        "cam 1 2 3 NaN 0",
        "cam 1e30 0 0 0 0",
        "cam 0 face",
        "cam ffffffff face",
    ] {
        assert!(r.session.console_checked(line).is_err(), "{line}");
    }
    r.console("cam 0 0 100 1e30 -1e30");
    assert!(r.step(&Input::default()).camera.pitch.abs() < 1.6);
}

/// Going through a door leaves the camera's space: it is put away.
#[test]
fn a_trip_puts_the_camera_back_on_the_player() {
    let mut r = ready();
    let door = format!("{:X}", fx::INN_CELLAR_DOOR);
    r.console(&format!("{door}.unlock"));
    r.console("cam 0 0 100 0 0");
    r.console(&format!("{door}.activate"));
    let by = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < by && place(&mut r) == "place interior Inn" {
        r.wait(1);
    }
    assert_ne!(place(&mut r), "place interior Inn");
    r.wait(2);
    assert_eq!(r.console("cam"), "camera on the player");
}

/// Over the game's data: before Orgnar's face, at his eyes' height, and
/// his own place unchanged.
#[test]
#[ignore = "needs the game's data"]
fn cam_stands_before_a_face() {
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    r.until("Orgnar to be run", 60, |s, _| {
        s.console_checked("cam 13486 face").is_ok()
    });
    let orgnar = sky_loadorder::GlobalFormId::new(0, 0x13486);
    let camera = r.step(&Input::default()).camera;
    let rt = r.session.runtime().expect("runtime");
    let feet = glam::Vec3::from(rt.position(orgnar).expect("placed"));
    let off = camera.position - feet;
    assert!(off.truncate().length() < 120.0, "{off}");
    assert!((90.0..140.0).contains(&off.z), "{off}");
    assert!(camera.forward().dot(-off) > 0.0, "it looks back at him");
}

/// Over the game's data: `strike` kills as the fight does: a sword, and a
/// spell, from the player; the corpse falls as a ragdoll and is thrown.
#[test]
#[ignore = "needs the game's data"]
fn strike_kills_with_a_weapon_or_a_spell() {
    // Camilla Valerius; Delphine, below, is essential.
    // Frostbite is a concentration spell whose damage lasts a second.
    for with in ["IronSword", "Firebolt", "Frostbite"] {
        let who = 0x0001_3488;
        let Some(mut r) = real::start(Place::Cell("RiverwoodRiverwoodTrader"), |_| {}) else {
            return;
        };
        let line = format!("strike {who:X} {with}");
        r.until("her to be run", 60, |s, _| s.console_checked(&line).is_ok());
        let id = sky_loadorder::GlobalFormId::new(0, who);
        assert!(r.session.runtime().expect("runtime").is_dead(id), "{with}");
        r.wait(30);
        assert!(
            r.session.collision().ragdoll_places(id.0).is_some(),
            "{with}"
        );
    }
    let Some(mut r) = real::start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    r.until("Delphine to be run", 60, |s, _| {
        s.console_checked("ai 13485")
            .is_ok_and(|a| a.contains("alive"))
    });
    let health = r.console("13485.getav health");
    assert!(r.session.console_checked("strike 13485 Healing").is_err());
    assert_eq!(r.console("13485.getav health"), health);
    let said = r.console("strike 13485 IronSword");
    assert!(said.ends_with("cannot die: it goes down"), "{said}");
    for line in [
        "strike player IronSword",
        "strike 13485 Gold001",
        "strike 0 IronSword",
    ] {
        assert!(r.session.console_checked(line).is_err(), "{line}");
    }
}

//! The running game ([`sky_game::session::Session`]) driven the way the
//! viewer drives it, without a window: a synthetic cell
//! ([`sky_world::testutil::doors_world`]), a [`RecordingScene`], no
//! renderer and the audio fake. No game data, no GPU.

use crate::common;

use std::time::Duration;

use common::{DT, boot, boot_from};
use sky_game::session::Input;
use winit::keyboard::KeyCode;

fn key(code: KeyCode) -> Input {
    Input::press(code)
}

#[test]
fn a_session_boots_over_a_synthetic_cell_and_steps_without_a_window() {
    let mut r = boot();
    let first = r.step(&Input::default());
    assert_eq!(first.fade, 0.0, "no trip under way");
    assert!(!first.quit);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    // The host shows the cell's references in the scene it was lent.
    r.until("the cell's references", 30, |_, scene| {
        !scene.instances.is_empty()
    });
    assert!(r.session.frame() > 2, "presented frames are counted");
    assert!(r.session.audio().is_some(), "the fake audio is open");
}

#[test]
fn keys_in_the_input_toggle_the_torch_light() {
    let mut r = boot();
    let before = r.step(&Input::default());
    assert!(before.lighting.points.is_empty());
    let on = r.step(&key(KeyCode::KeyL));
    assert_eq!(on.lighting.points.len(), 1, "the torch lights the player");
    let eye = on.camera.position;
    assert_eq!(on.lighting.points[0].position, eye);
    let off = r.step(&key(KeyCode::KeyL));
    assert!(off.lighting.points.is_empty());
}

#[test]
fn the_movement_keys_fly_the_camera() {
    let mut r = boot();
    let at = r.step(&key(KeyCode::KeyN)).camera;
    let mut held = key(KeyCode::KeyW);
    let mut last = at;
    for _ in 0..10 {
        last = r.step(&held).camera;
        held = Input::default();
    }
    let moved = last.position - at.position;
    assert!(
        moved.dot(at.forward()) > 1.0,
        "flying forward moves along the view: {moved:?}"
    );
}

#[test]
fn a_quicksave_and_a_quickload_put_the_game_back() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 321.0);
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 55.0);
    r.step(&key(KeyCode::F9));
    r.until("the save to load", 60, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 321.0).abs() < 1e-3)
    });
}

#[test]
fn the_players_death_loads_the_last_save() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the player to be dead", 10, |s, _| s.is_dead());
    // After fPlayerDeathReloadTime the newest save loads, and the player
    // lives again.
    let mut dead_for = 0.0;
    while r.session.is_dead() {
        r.step(&Input::default());
        dead_for += DT;
        assert!(dead_for < 120.0, "the reload never came");
        std::thread::sleep(Duration::from_micros(500));
    }
    assert!(dead_for >= sky_game::player::DEATH_RELOAD_TIME - 0.1);
    assert!(!r.session.runtime().expect("runtime").is_dead(me));
}

#[test]
fn a_session_started_at_a_frame_counts_from_it() {
    // The frames the window presented while the session loaded: its clock
    // is the window's (what `--screenshot-at` and the scripted input read).
    let mut r = boot_from(1000, |_| {});
    assert_eq!(r.session.frame(), 1000);
    r.step(&Input::default());
    assert_eq!(r.session.frame(), 1001);
}

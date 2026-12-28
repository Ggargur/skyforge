//! A script's hold on the controls, the view and the screen, in a session
//! over a synthetic cell ([`sky_world::testutil::doors_world`]).

use crate::common;

use common::{Headless, boot};
use sky_game::session::{Input, Pointer};
use sky_runtime::player_controls::{
    ControlsState, Fade, LOOKING, MOVEMENT, NO_SAVING, NO_WAITING, SHOW_DISABLED,
};
use winit::keyboard::KeyCode;

fn booted() -> Headless {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r
}

fn edit(r: &mut Headless, f: impl FnOnce(&mut ControlsState)) {
    r.session.runtime_mut().expect("scripts").edit_controls(f);
}

fn turn(dx: f32) -> Input {
    Input {
        pointer: vec![Pointer::Motion { dx, dy: 0.0 }],
        ..Input::default()
    }
}

#[test]
fn the_movement_keys_walk_only_while_movement_is_the_players() {
    let mut r = booted();
    let at = |r: &mut Headless, input: &Input| r.step(input).camera.position.truncate();
    edit(&mut r, |c| c.disabled = MOVEMENT);
    let start = at(&mut r, &Input::default());
    at(&mut r, &Input::press(KeyCode::KeyW));
    for _ in 0..30 {
        assert_eq!(at(&mut r, &Input::default()), start);
    }
    edit(&mut r, |c| c.disabled = 0);
    r.until("the player to walk", 30, |s, _| {
        s.camera().position.truncate() != start
    });
}

#[test]
fn the_mouse_looks_only_while_looking_is_the_players() {
    let mut r = booted();
    let yaw = r.step(&Input::default()).camera.yaw;
    edit(&mut r, |c| c.disabled = LOOKING);
    assert_eq!(r.step(&turn(100.0)).camera.yaw, yaw);
    edit(&mut r, |c| c.disabled = 0);
    assert_ne!(r.step(&turn(100.0)).camera.yaw, yaw);
}

#[test]
fn chargen_refuses_to_save_and_to_wait() {
    let mut r = booted();
    edit(&mut r, |c| c.chargen = NO_SAVING);
    r.step(&Input::press(KeyCode::F5));
    let said = r.session.last_notice().map(str::to_owned);
    assert_eq!(
        said.as_deref(),
        Some("The game could not be saved: saving is turned off for now")
    );
    // The message only where the script asks for it.
    edit(&mut r, |c| c.chargen = NO_WAITING);
    r.step(&Input::press(KeyCode::KeyT));
    r.step(&Input::release(KeyCode::KeyT));
    assert_eq!(r.session.last_notice().map(str::to_owned), said);
    edit(&mut r, |c| c.chargen = NO_WAITING | SHOW_DISABLED);
    r.step(&Input::press(KeyCode::KeyT));
    assert_eq!(r.session.last_notice(), Some("Your controls are disabled."));
}

#[test]
fn a_fade_darkens_the_frame_and_goes_on_with_the_game() {
    let mut r = booted();
    edit(&mut r, |c| {
        c.fade = Some(Fade {
            out: false,
            white: false,
            before: 0.0,
            duration: common::DT * 4.0,
            elapsed: 0.0,
        })
    });
    let first = r.step(&Input::default()).fade;
    assert!(first > 0.5 && first < 1.0, "{first}");
    for _ in 0..5 {
        r.step(&Input::default());
    }
    assert_eq!(r.step(&Input::default()).fade, 0.0);
}

#[test]
fn a_script_takes_the_view_and_the_switch_takes_it_back() {
    let mut r = booted();
    let behind = |r: &mut Headless, input: &Input| {
        let camera = r.step(input).camera.position;
        camera.distance(r.session.camera().position) > 50.0
    };
    assert!(!behind(&mut r, &Input::default()), "first person");
    edit(&mut r, |c| c.view = Some(true));
    assert!(behind(&mut r, &Input::default()));
    // The player's own switch goes on as before.
    r.step(&Input::press(KeyCode::KeyF));
    r.step(&Input::release(KeyCode::KeyF));
    assert!(!behind(&mut r, &Input::default()));
    // Dead, the view is behind the body, whatever is asked.
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    assert!(rt.kill(me, None));
    r.step(&Input::default());
    edit(&mut r, |c| c.view = Some(false));
    assert!(behind(&mut r, &Input::default()));
}

#[test]
fn a_shake_swings_the_picture_and_not_the_aim() {
    let mut r = booted();
    let yaw = r.step(&Input::default()).camera.yaw;
    let rt = r.session.runtime_mut().expect("scripts");
    rt.shake_camera(1.0, 2.0);
    let swung: Vec<f32> = (0..10)
        .map(|_| r.step(&Input::default()).camera.yaw)
        .collect();
    assert!(swung.iter().any(|y| (y - yaw).abs() > 0.005), "{swung:?}");
    assert_eq!(r.session.camera().yaw, yaw, "what is aimed at");
}

//! The dead player's fall over the vanilla data; never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it death_fall_real:: -- --ignored --nocapture`

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::player::Act;
use sky_game::player_body::{PLAYER_KEY, PLAYER_REF, VIEW_MODEL_KEY};
use sky_game::session::Input;
use sky_game::sink::SceneSink;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// How high over `feet` the corpse's pelvis (its ragdoll's first body) lies.
fn hips(r: &Headless, feet: Vec3) -> f32 {
    let places = r.session.collision().ragdoll_places(u64::from(PLAYER_REF));
    let places = places.expect("the dead player has a ragdoll");
    places[0].z - feet.z
}

fn fallen(r: &Headless) -> bool {
    let bones = r.session.collision().ragdoll(u64::from(PLAYER_REF));
    bones.is_some()
}

/// Kills the player (`console`), and sees the body come down and the view
/// go behind it; then loads the quicksave made before, and plays on.
fn die_and_load(third_person: bool) {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |c| {
        c.third_person = third_person;
    }) else {
        return;
    };
    r.console("player.additem 00012eb7 1");
    r.console("player.equipitem 00012eb7");
    r.wait(90);
    r.quicksave();
    let feet = r.feet();
    assert!(!fallen(&r));

    let said = r.console("player.kill");
    let view = {
        r.wait(150);
        r.step(&Input::default())
    };
    assert!(r.session.is_dead(), "{said}");
    let height = hips(&r, feet);
    let from_eye = view.camera.position.distance(r.session.camera().position);
    eprintln!("third {third_person}: hips {height}, the view {from_eye} from the eye");
    assert!(height < 30.0, "the hips are {height} over the floor");
    assert!(from_eye > 50.0, "the view stays in the head: {from_eye}");
    assert!(r.scene.has_actor(PLAYER_KEY));
    assert!(!r.scene.has_actor(VIEW_MODEL_KEY), "the arms stay");
    assert_eq!(view.prompt, None);

    r.quickload();
    r.wait(60);
    assert!(!r.session.is_dead());
    assert!(!fallen(&r), "the ragdoll stays");
    let view = r.step(&Input::default());
    let eye = r.session.camera().position;
    assert_eq!(view.camera.position.distance(eye) > 50.0, third_person);
    assert_eq!(r.scene.has_actor(VIEW_MODEL_KEY), !third_person);
    assert!((eye.z - r.feet().z - EYE_HEIGHT).abs() < 10.0);
    let before = r.feet();
    r.hold(KeyCode::KeyW, 60);
    assert!(r.feet().distance(before) > 50.0, "cannot walk");
    r.step(&Input::act(Act::Attack));
    r.wait(90);
    let body = if third_person {
        PLAYER_KEY
    } else {
        VIEW_MODEL_KEY
    };
    assert!(r.scene.weapons_drawn.contains_key(body), "cannot draw");

    // And it dies and falls again.
    let feet = r.feet();
    r.console("player.kill");
    r.wait(150);
    assert!(hips(&r, feet) < 30.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dead_player_falls_in_third_person_and_a_load_stands_it_up() {
    die_and_load(true);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_dead_player_falls_in_first_person_and_the_view_goes_out() {
    die_and_load(false);
}

/// With no save to load it stays dead, on the floor, with nothing of the
/// living on the screen.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn with_no_save_the_body_stays_and_the_arms_and_the_prompt_go() {
    let Some(mut r) = start(Place::Cell("EmbershardMine01"), |_| {}) else {
        return;
    };
    let feet = r.feet();
    r.console("player.kill");
    r.wait(600);
    let view = r.step(&Input::default());
    assert!(r.session.is_dead());
    assert!(hips(&r, feet) < 30.0);
    assert!(!r.scene.has_actor(VIEW_MODEL_KEY));
    assert_eq!(view.prompt, None);
}

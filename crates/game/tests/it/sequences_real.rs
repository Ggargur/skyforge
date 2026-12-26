//! Objects whose graph plays the model's own sequences, on the real game
//! data: a word on the floor of High Hrothgar teaches, and the word wall
//! of Bleak Falls Barrow lights up and goes dark again.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it sequences_real:: -- --ignored`

use glam::Vec3;
use sky_game::keys::KeyAction;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{Place, start};
use sky_game::adapt::EYE_HEIGHT;
use winit::keyboard::KeyCode;

const MQ105: GlobalFormId = GlobalFormId(0x0002_42BA);
/// The word "Ro" on the floor and the trigger its script enables once its
/// sequence `Play` has ended.
const WORD: GlobalFormId = GlobalFormId(0x000B_604D);
const WORD_MODEL: &str = "meshes/effects/greybeardwords/fxgreybeardshoutro.nif";
const WORD_TRIGGER: GlobalFormId = GlobalFormId(0x000C_2D4E);
/// The floor beside the word, outside its trigger, and the word.
const BESIDE: Vec3 = Vec3::new(-500.0, -1161.0, -985.0);
const AT_WORD: Vec3 = Vec3::new(-252.0, -1161.0, -977.0);

/// The wall of Bleak Falls Barrow's word.
const WALL: &str = "meshes/dungeons/nordic/chambers/powerwordfus.nif";
/// The marker the player looks at to learn it, and the way out from the
/// wall towards the middle of the trigger.
const MARKER: Vec3 = Vec3::new(-7875.7, 188.1, 651.7);
const AWAY: Vec3 = Vec3::new(0.625, -0.78, 0.0);
const FLOOR: f32 = 533.0;
const WORD_FUS: GlobalFormId = GlobalFormId(0x0001_3E22);

fn enabled(r: &mut Headless, id: GlobalFormId) -> bool {
    !(r.session.runtime_mut().expect("runtime")).is_disabled(id)
}

/// Turns the player to `at`.
fn face(r: &mut Headless, at: Vec3) {
    let to = at - r.session.camera().position;
    r.session
        .look(to.y.atan2(to.x), (to.z / to.length()).asin());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_word_on_the_floor_teaches_even_when_saved_as_it_appears() {
    let Some(mut r) = start(Place::Cell("HighHrothgar"), |c| {
        c.start_pos = Some(BESIDE + Vec3::Z * EYE_HEIGHT);
    }) else {
        return;
    };
    r.wait(60);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.start_quest(MQ105));
    assert!(rt.set_stage(MQ105, 60));
    rt.set_disabled(WORD, false);
    r.wait(90);
    assert!(!enabled(&mut r, WORD_TRIGGER), "still appearing");

    let save = r.save_path();
    r.step(&Input::action(KeyAction::QuickSave));
    r.until("the save", 60, |_, _| save.exists());
    let before = r.scene.playing.get(WORD_MODEL).cloned();
    assert_eq!(before.as_ref().expect("told").sequences, ["Play"]);
    r.step(&Input::action(KeyAction::QuickLoad));
    // Told anew: the scene goes on with one it is told of again.
    r.until("the word again", 60, |_, scene| {
        std::thread::sleep(std::time::Duration::from_millis(1));
        let told = scene.playing.get(WORD_MODEL);
        told != before.as_ref() && told.is_some_and(|p| p.sequences == ["Play"])
    });
    assert!(!enabled(&mut r, WORD_TRIGGER), "it appears again");
    r.until("the trigger", 90, |s, _| {
        std::thread::sleep(std::time::Duration::from_millis(1));
        (s.runtime_mut()).is_some_and(|rt| !rt.is_disabled(WORD_TRIGGER))
    });
    // And walked on.
    face(&mut r, AT_WORD + Vec3::Z * EYE_HEIGHT);
    r.step(&Input::press(KeyCode::KeyW));
    r.until("stage 70", 30, |s, _| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        (s.runtime().and_then(|rt| rt.quest(MQ105))).is_some_and(|q| q.stage >= 70)
    });
}

/// A session with the player in the air `out` units from the wall's
/// marker, the scripts running, outside what the trigger sees.
fn before_the_wall(out: f32) -> Option<Headless> {
    let feet = (MARKER + AWAY * out).with_z(FLOOR);
    let mut r = start(Place::Cell("BleakFallsBarrow02"), |c| {
        c.fly = true;
        c.start_pos = Some(feet + Vec3::Z * EYE_HEIGHT);
    })?;
    r.wait(120);
    Some(r)
}

/// Sets the player down, so that the trigger sees it come in.
fn come_in(r: &mut Headless) {
    r.step(&Input::action(KeyAction::ToggleFly));
    face(r, MARKER);
}

fn until_wall_plays(r: &mut Headless, sequence: &str) {
    face(r, MARKER);
    r.until(sequence, 40, |_, scene| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        let told = scene.playing.get(WALL);
        told.is_some_and(|p| p.sequences.iter().any(|s| s == sequence))
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_word_wall_of_bleak_falls_barrow_is_lit_from_afar_and_a_load_puts_it_out() {
    let Some(mut r) = before_the_wall(1500.0) else {
        return;
    };
    let save = r.save_path();
    r.step(&Input::action(KeyAction::QuickSave));
    r.until("the save", 60, |_, _| save.exists());
    come_in(&mut r);
    until_wall_plays(&mut r, "Dark1Loop");
    r.step(&Input::action(KeyAction::QuickLoad));
    r.until("the dark wall", 40, |_, scene| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        !scene.playing.contains_key(WALL)
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_word_wall_of_bleak_falls_barrow_lights_up_and_goes_dark_once_learned() {
    let Some(mut r) = before_the_wall(180.0) else {
        return;
    };
    come_in(&mut r);
    r.until("the word", 40, |s, _| {
        std::thread::sleep(std::time::Duration::from_millis(2));
        s.runtime().is_some_and(|rt| rt.is_word_known(WORD_FUS))
    });
    // Its light, and then the slow way back to dark stone.
    until_wall_plays(&mut r, "Light");
    until_wall_plays(&mut r, "Fade");
}

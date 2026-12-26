//! Whirlwind Sprint over the game's data (issue #514): the timed gates of
//! Ustengrav are passed by the shout and by no plain sprint, and the gate
//! of the trial at High Hrothgar stops it shut and lets it through open.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it whirlwind_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// The first trigger of the stones and the last gate they open.
const FIRST_TRIGGER: Vec3 = Vec3::new(-1740.7, -1082.5, -976.5);
const LAST_GATE: Vec3 = Vec3::new(57.5, -480.6, -1104.5);

/// The player knows the first `words` of Whirlwind Sprint and holds it.
fn learn(r: &mut Headless, words: usize) {
    let rt = r.session.runtime_mut().expect("runtime");
    let shout = rt.find_shout("WhirlwindSprintShout").expect("the shout");
    for w in shout.words.iter().take(words).filter_map(|w| w.word) {
        assert!(rt.unlock_word(w));
    }
    let me = rt.player();
    assert!(rt.equip_shout(me, shout.id));
}

/// Sprints from the player's place toward `to` for up to `seconds`,
/// shouting once when it is `shout_at` units on. Returns how far along
/// that line it got, and the longest way one frame took it.
fn run(r: &mut Headless, to: Vec3, shout_at: Option<f32>, seconds: f32) -> (f32, f32) {
    let from = r.feet();
    let way = (to - from).truncate().normalize();
    r.face(to.truncate().extend(r.session.camera().position.z));
    r.step(&Input::press(KeyCode::AltLeft));
    r.step(&Input::press(KeyCode::KeyW));
    let (mut far, mut fastest, mut last) = (0.0f32, 0.0f32, 0.0f32);
    let mut shout = shout_at;
    for _ in 0..(seconds * 60.0) as usize {
        let input = match shout {
            Some(at) if far >= at => {
                shout = None;
                r.step(&Input::press(KeyCode::KeyZ));
                Input::release(KeyCode::KeyZ)
            }
            _ => Input::default(),
        };
        r.step(&input);
        let along = (r.feet() - from).truncate().dot(way);
        fastest = fastest.max(along - last);
        last = along;
        far = far.max(along);
    }
    r.step(&Input::release(KeyCode::KeyW));
    r.step(&Input::release(KeyCode::AltLeft));
    r.wait(120);
    (far, fastest)
}

/// Before the stones of Ustengrav, with the way to their gates.
fn ustengrav(third_person: bool) -> Option<(Headless, Vec3, f32)> {
    let way = (LAST_GATE - FIRST_TRIGGER).truncate().normalize();
    let feet = (FIRST_TRIGGER.truncate() - way * 300.0).extend(-1080.0);
    let mut r = start(Place::Cell("Ustengrav02"), |c| {
        c.start_pos = Some(feet + Vec3::Z * EYE_HEIGHT);
        c.third_person = third_person;
    })?;
    // The triggers' scripts wait a second after they load.
    r.wait(180);
    let to = (LAST_GATE.truncate() + way * 600.0).extend(LAST_GATE.z);
    let gates = (LAST_GATE - r.feet()).truncate().dot(way);
    Some((r, to, gates))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sprint_does_not_get_through_the_gates_of_ustengrav() {
    let Some((mut r, to, gates)) = ustengrav(false) else {
        return;
    };
    let (far, _) = run(&mut r, to, None, 6.0);
    eprintln!("sprint: {far:.0} of {gates:.0} to the last gate");
    // Past the stones, short of the last gate.
    assert!(far > 900.0 && far < gates - 30.0, "{far} {gates}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whirlwind_sprint_gets_through_the_gates_of_ustengrav() {
    for third_person in [false, true] {
        let Some((mut r, to, gates)) = ustengrav(third_person) else {
            return;
        };
        learn(&mut r, 1);
        // At the third stone: 300 before the first trigger and 540 from
        // it to the third.
        let (far, fastest) = run(&mut r, to, Some(850.0), 6.0);
        eprintln!("shout: {far:.0} of {gates:.0}, {fastest:.0} in a frame");
        assert!(far > gates + 80.0, "{far} {gates}");
        // Swept, not put: no frame is a jump.
        assert!(fastest < 200.0, "{fastest}");
    }
}

/// The trial at High Hrothgar: where the player waits and its gate.
const TRIAL_START: Vec3 = Vec3::new(55373.0, -34904.0, 23460.0);
const TRIAL_GATE: Vec3 = Vec3::new(55530.0, -34147.0, 23515.0);
const TRIAL_GATE_REF: GlobalFormId = GlobalFormId(0x0003_FAFB);

/// Shouts two words from the start at the gate; how far along the way to
/// it the player got.
fn shout_at_the_gate(r: &mut Headless) -> f32 {
    let from = r.feet();
    let way = (TRIAL_GATE - from).truncate().normalize();
    r.face(TRIAL_GATE.truncate().extend(r.session.camera().position.z));
    r.hold(KeyCode::KeyZ, 90);
    r.wait(90);
    (r.feet() - from).truncate().dot(way)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_trials_gate_stops_the_shout_shut_and_lets_it_through_open() {
    for open in [false, true] {
        let Some(mut r) = start(Place::Spot("Tamriel", TRIAL_START), |_| {}) else {
            return;
        };
        learn(&mut r, 2);
        r.wait(60);
        if open {
            let rt = r.session.runtime_mut().expect("runtime");
            let me = rt.player();
            rt.activate(TRIAL_GATE_REF, Some(me));
            r.wait(240);
        }
        let gate = (TRIAL_GATE - r.feet()).truncate().length();
        let far = shout_at_the_gate(&mut r);
        eprintln!("trial, open {open}: {far:.0} of {gate:.0} to the gate");
        if open {
            assert!(far > gate + 200.0, "{far} {gate}");
        } else {
            assert!(far > gate - 150.0 && far < gate, "{far} {gate}");
        }
    }
}

/// One word from a stand carries the player the way its clip says (1000
/// units for `whirlwindsprint_medium`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_word_carries_the_player_about_a_thousand_units() {
    let Some(mut r) = start(Place::Spot("Tamriel", TRIAL_START), |_| {}) else {
        return;
    };
    learn(&mut r, 1);
    r.wait(60);
    let eye = r.session.camera().position.z;
    // Away from the gate.
    let back = r.feet() * 2.0 - TRIAL_GATE;
    r.face(back.truncate().extend(eye));
    let from = r.feet();
    r.tap(KeyCode::KeyZ);
    r.wait(120);
    let gone = (r.feet() - from).truncate().length();
    eprintln!("one word: {gone:.0}");
    assert!((gone - 1000.0).abs() < 40.0, "{gone}");
}

/// A quickload in the middle of the dash: the player is where the save
/// has it, and stays there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_ends_a_dash_under_way() {
    let Some(mut r) = start(Place::Spot("Tamriel", TRIAL_START), |_| {}) else {
        return;
    };
    learn(&mut r, 2);
    r.wait(60);
    r.face(TRIAL_GATE.truncate().extend(r.session.camera().position.z));
    r.quicksave();
    let saved = r.feet();
    r.hold(KeyCode::KeyZ, 60);
    r.until("the dash under way", 30, |s, _| {
        (s.camera().position - Vec3::Z * EYE_HEIGHT).distance(saved) > 200.0
    });
    r.quickload();
    r.wait(120);
    assert!(r.feet().distance(saved) < 8.0, "{} {saved}", r.feet());
}

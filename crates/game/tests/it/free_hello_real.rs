//! An actor with nothing to discuss says its line and leaves the player
//! free (issue #525): Vex in the Ragged Flagon on a new game, whose hello
//! is flagged goodbye. Needs a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it free_hello_real:: -- --ignored --nocapture
//! ```

use sky_game::session::{Input, Pointer};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const VEX: GlobalFormId = GlobalFormId(0x0002_8938);

/// The voice files played so far (others in the room talk too).
fn voices(r: &Headless) -> Vec<String> {
    let audio = r.session.audio().expect("audio");
    let played = audio.out.played.iter().map(|p| p.1.clone());
    played.filter(|p| p.ends_with(".fuz")).collect()
}

fn times(r: &Headless, voice: &str) -> usize {
    voices(r).iter().filter(|p| *p == voice).count()
}

fn subtitle(r: &mut Headless) -> Option<String> {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    hud.shown_subtitle().map(str::to_owned)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_hello_with_nothing_to_discuss_leaves_the_player_free() {
    let cell = Place::Cell("RiftenRaggedFlagon");
    let Some(mut r) = start(cell, |c| c.ui.on = true) else {
        return;
    };
    r.until("the menus", 60, |s, _| s.talk_to(VEX));
    r.wait(5);
    assert!(!r.session.menu_open(), "no menu");
    assert_eq!(r.session.runtime().and_then(|r| r.dialogue_with()), None);
    let hers = voices(&r).pop().expect("her voice");
    // No other line of hers over it (an approach hello).
    let folder = &hers[..hers.rfind('/').expect("a folder")];
    let own = voices(&r).iter().filter(|p| p.starts_with(folder)).count();
    assert_eq!(own, 1, "{:?}", voices(&r));
    let said = subtitle(&mut r).expect("a subtitle");
    assert!(said.starts_with("Vex: "), "{said}");

    // Activated again while it speaks: nothing.
    assert!(r.session.talk_to(VEX));
    r.wait(5);
    assert_eq!(times(&r, &hers), 1);

    // The player walks and looks about.
    let from = r.session.camera().position;
    let yaw = r.session.camera().yaw;
    r.step(&Input {
        pointer: vec![Pointer::Motion { dx: 200.0, dy: 0.0 }],
        ..Input::default()
    });
    assert!((r.session.camera().yaw - yaw).abs() > 0.01, "look");
    r.hold(KeyCode::KeyS, 30);
    let at = r.session.camera().position;
    assert!(at.distance(from) > 20.0, "moved from {from} to {at}");

    // A save is taken under the line, and loading it leaves none.
    r.quicksave();
    r.wait(30);
    assert!(subtitle(&mut r).is_some(), "still speaking");
    r.quickload();
    r.wait(5);
    // Not the line left behind: she may have greeted anew, with another.
    assert!(!r.session.menu_open());

    // An arrest asked for while she says one has its dialogue.
    assert!(r.session.talk_to(VEX));
    r.wait(5);
    assert!(!r.session.menu_open(), "no menu");
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_arresting(Some(VEX));
    assert!(r.session.talk_to(VEX));
    r.wait(5);
    assert!(r.session.menu_open(), "the arrest's menu");
}

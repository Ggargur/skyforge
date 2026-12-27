//! The console in a running game, headless: the game's `console.swf` over
//! play and over a menu, fed keys as the window gives them.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it console_screen_real:: -- --ignored --nocapture
//! ```

use sky_game::session::{Input, Key};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};

fn start() -> Option<Headless> {
    real::start(Place::Cell("WhiterunBanneredMare"), |c| c.ui.on = true)
}

fn key(code: KeyCode, pressed: bool, repeat: bool, text: Option<char>) -> Input {
    Input {
        keys: vec![Key {
            code,
            pressed,
            repeat,
            text,
        }],
        ..Input::default()
    }
}

/// Pressed and let go.
fn tap(r: &mut Headless, code: KeyCode, text: Option<char>) {
    r.step(&key(code, true, false, text));
    r.step(&key(code, false, false, None));
}

/// The console key, on a keyboard where it types an apostrophe.
fn toggle(r: &mut Headless) {
    tap(r, KeyCode::Backquote, Some('\''));
}

fn type_line(r: &mut Headless, line: &str) {
    for c in line.chars() {
        // Which key typed it is the layout's matter.
        let code = if c == ' ' {
            KeyCode::Space
        } else {
            KeyCode::KeyW
        };
        tap(r, code, Some(c));
    }
}

fn is_open(r: &mut Headless) -> bool {
    r.session.ui_mut().is_some_and(|u| u.console_open())
}

fn entry(r: &mut Headless) -> String {
    let ui = r.session.ui_mut().expect("menus");
    ui.console().expect("the console").entry()
}

fn history(r: &mut Headless) -> String {
    let ui = r.session.ui_mut().expect("menus");
    ui.console().expect("the console").history()
}

fn run_line(r: &mut Headless, line: &str) {
    type_line(r, line);
    tap(r, KeyCode::Enter, None);
}

#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn a_line_typed_is_run_and_the_game_gets_no_key() {
    let Some(mut r) = start() else {
        return;
    };
    let feet = r.feet();
    toggle(&mut r);
    assert!(is_open(&mut r) && r.session.world_paused());
    r.wait(30);
    assert_eq!(entry(&mut r), "", "the console key types nothing");
    assert!(r.session.console("state").contains("menu console"));

    run_line(&mut r, "player.getav health");
    let said = history(&mut r);
    assert!(said.contains("player.getav health\n"), "{said:?}");
    assert!(said.contains("health >> "), "{said:?}");
    assert_eq!(entry(&mut r), "");

    // Editing, and the history's two ways.
    type_line(&mut r, "helpx");
    tap(&mut r, KeyCode::Backspace, None);
    assert_eq!(entry(&mut r), "help");
    tap(&mut r, KeyCode::ArrowUp, None);
    assert_eq!(entry(&mut r), "player.getav health");
    tap(&mut r, KeyCode::Enter, None);
    type_line(&mut r, "help");
    tap(&mut r, KeyCode::Enter, None);
    assert!(history(&mut r).contains("getstage <quest>"));
    tap(&mut r, KeyCode::ArrowUp, None);
    tap(&mut r, KeyCode::ArrowUp, None);
    assert_eq!(entry(&mut r), "player.getav health");
    tap(&mut r, KeyCode::ArrowDown, None);
    assert_eq!(entry(&mut r), "help");
    tap(&mut r, KeyCode::PageUp, None);
    tap(&mut r, KeyCode::PageDown, None);

    // W held: nobody walks, and it stops nothing when the console closes.
    r.step(&key(KeyCode::KeyW, true, false, Some('w')));
    for _ in 0..30 {
        r.step(&key(KeyCode::KeyW, true, true, Some('w')));
    }
    r.step(&key(KeyCode::KeyW, false, false, None));
    assert_eq!(r.feet(), feet);

    // Escape closes, and does not open the journal.
    tap(&mut r, KeyCode::Escape, None);
    r.wait(30);
    assert!(!is_open(&mut r) && !r.session.menu_open());
    assert!(!r.session.world_paused());

    // Open again: the history is there, the line is as left (the movie
    // empties it), and the console key closes.
    toggle(&mut r);
    r.wait(30);
    assert_eq!(entry(&mut r), "");
    assert!(history(&mut r).contains("health >> "));
    tap(&mut r, KeyCode::ArrowUp, None);
    assert_eq!(entry(&mut r), "help");
    toggle(&mut r);
    // Shut and opened again while it slides.
    toggle(&mut r);
    toggle(&mut r);
    r.wait(60);
    assert!(!is_open(&mut r) && !r.session.menu_open());
}

#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn a_key_held_from_play_walks_on_when_the_console_closes() {
    let Some(mut r) = start() else {
        return;
    };
    r.step(&Input::press(KeyCode::KeyS));
    toggle(&mut r);
    for _ in 0..5 {
        r.step(&key(KeyCode::KeyS, true, true, Some('s')));
    }
    assert_eq!(entry(&mut r), "", "held since before: it types nothing");
    let at = r.feet();
    toggle(&mut r);
    r.wait(40);
    assert!(r.feet().distance(at) > 1.0, "he walks on");
}

#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn the_console_opens_over_a_menu_and_the_dead_and_acts_on_prid() {
    let Some(mut r) = start() else {
        return;
    };
    // The inventory, the console over it: Escape closes the console only.
    r.tap(KeyCode::KeyI);
    r.until("the inventory", 30, |s, _| s.menu_open());
    toggle(&mut r);
    run_line(&mut r, "prid player");
    let said = history(&mut r);
    assert!(
        said.contains("selected ") && said.contains("(00000014)"),
        "{said}"
    );
    // Tab is the menu's key to leave; the console has it.
    tap(&mut r, KeyCode::Tab, Some('\t'));
    r.wait(30);
    assert!(is_open(&mut r), "Tab does not close it");
    tap(&mut r, KeyCode::Escape, None);
    r.wait(30);
    assert!(!is_open(&mut r) && r.session.menu_open(), "the inventory");
    tap(&mut r, KeyCode::Escape, None);
    r.wait(30);
    assert!(!r.session.menu_open());

    // Dead: the console opens and answers.
    toggle(&mut r);
    run_line(&mut r, "player.kill");
    tap(&mut r, KeyCode::Escape, None);
    r.wait(10);
    toggle(&mut r);
    assert!(is_open(&mut r));
    run_line(&mut r, "player.getav health");
    assert!(history(&mut r).contains("health >> "));
}

/// `coc` typed in the console: the loading screen comes up under it, the
/// console closes and opens over the screen, and the trip ends.
#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn the_console_opens_over_the_loading_screen() {
    let Some(mut r) = start() else {
        return;
    };
    toggle(&mut r);
    run_line(&mut r, "coc RiverwoodSleepingGiantInn");
    r.until("the loading screen", 60, |s, _| s.loading_screen_up());
    assert!(is_open(&mut r));
    toggle(&mut r);
    assert!(!is_open(&mut r));
    toggle(&mut r);
    assert!(is_open(&mut r) && r.session.loading_screen_up());
    // The player lands once the console is shut: the world stands still.
    r.until("the screen gone", 120, |s, _| !s.loading_screen_up());
    assert!(is_open(&mut r) && r.session.world_paused());
    run_line(&mut r, "state");
    let said = history(&mut r);
    assert!(
        said.contains("place interior RiverwoodSleepingGiantInn"),
        "{said}"
    );
    toggle(&mut r);
    r.until("he stands", 60, |s, _| s.stands());
}

/// Enter and the key that closes, both in one slow frame: the line still
/// runs.
#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn a_line_entered_in_the_frame_the_console_closes_is_run() {
    let Some(mut r) = start() else {
        return;
    };
    for (closer, angle) in [(KeyCode::Backquote, 90), (KeyCode::Escape, 180)] {
        toggle(&mut r);
        type_line(&mut r, &format!("player.setangle z {angle}"));
        let mut both = key(KeyCode::Enter, true, false, None);
        both.keys.extend(key(closer, true, false, None).keys);
        r.step(&both);
        r.step(&key(KeyCode::Enter, false, false, None));
        r.step(&key(closer, false, false, None));
        assert!(!is_open(&mut r));
        let state = r.session.console("state");
        assert!(state.contains(&format!("facing {angle}")), "{state}");
        r.wait(30);
    }
}

/// `activate` is refused under a menu, and the console is not that menu.
#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn activate_typed_in_the_console_is_not_refused_for_the_console() {
    let Some(mut r) = start() else {
        return;
    };
    toggle(&mut r);
    run_line(&mut r, "000813BA.activate");
    let said = history(&mut r);
    assert!(said.contains("activated "), "{said}");
    // And goes on, the world stopped by the console or not: the way out is
    // taken.
    let inside = r.session.console("state");
    run_line(&mut r, "00016072.activate");
    toggle(&mut r);
    r.until("the trip the door was activated for", 60, |s, _| {
        let now = s.console("state");
        now.lines().nth(1) != inside.lines().nth(1)
    });
}

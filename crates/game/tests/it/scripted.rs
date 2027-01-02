//! The smoke flags as scripted input: a [`ScriptedInput`] built from flag
//! values plays the player into a headless session (see `common`), at the
//! frames the flags name, by the session's own frame clock.

use crate::common;

use std::time::Duration;

use common::{Headless, boot, boot_from};
use sky_game::keys::KeyAction;
use sky_game::player::Act;
use sky_game::scripted::{Script, ScriptedInput};
use sky_game::session::{Gifts, Input};
use sky_game::travel::SpaceKey;
use sky_world::testutil::{self as fx, gid};

/// One frame as the viewer runs it: the script's input, then the step.
fn play(r: &mut Headless, scripted: &mut ScriptedInput) -> Input {
    let input = scripted.drive(&mut r.session);
    r.step(&input);
    input
}

/// Plays until the scripts run (the script has nothing due before).
fn start_scripts(r: &mut Headless, scripted: &mut ScriptedInput) {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while r.session.runtime().is_none() {
        assert!(std::time::Instant::now() < end, "the scripts never started");
        play(r, scripted);
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn script_of(f: impl FnOnce(&mut Script)) -> ScriptedInput {
    let mut script = Script::default();
    f(&mut script);
    ScriptedInput::new(script)
}

#[test]
fn an_empty_script_does_nothing() {
    let mut r = boot();
    let mut scripted = ScriptedInput::new(Script::default());
    for _ in 0..20 {
        assert!(play(&mut r, &mut scripted).is_empty());
    }
    start_scripts(&mut r, &mut scripted);
    for _ in 0..20 {
        assert!(play(&mut r, &mut scripted).is_empty());
    }
}

#[test]
fn a_quicksave_is_pressed_on_its_frame_by_the_sessions_clock() {
    // `--quicksave-at 2000` after 1000 frames were drawn while loading: F5
    // is pressed on window frame 2000, the same clock as `--screenshot-at`,
    // and the save is written.
    let mut r = boot_from(1000, |_| {});
    let mut scripted = script_of(|s| s.quicksave_at = Some(2000));
    start_scripts(&mut r, &mut scripted);
    assert!(r.session.frame() < 2000, "the scripts started in time");
    while r.session.frame() < 2000 {
        assert!(play(&mut r, &mut scripted).is_empty(), "nothing before");
    }
    std::thread::sleep(Duration::from_millis(300));
    let path = r.save_path();
    assert!(!path.exists(), "no quicksave before frame 2000");
    assert_eq!(r.session.frame(), 2000);
    let at = play(&mut r, &mut scripted);
    assert_eq!(at.actions, vec![KeyAction::QuickSave]);
    assert_eq!(r.session.frame(), 2001);
    r.until("the save to be written", 30, |_, _| path.exists());
    // Once.
    assert!(play(&mut r, &mut scripted).is_empty());
}

#[test]
fn a_quickload_puts_the_game_back() {
    let mut r = boot();
    let mut scripted = script_of(|s| {
        s.quicksave_at = Some(0);
        s.quickload_at = Some(1_000_000);
    });
    // The scripts must be up for the save to be taken: the save waits in
    // the script until then.
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 321.0);
    play(&mut r, &mut scripted);
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 55.0);
    let mut load = script_of(|s| s.quickload_at = Some(r.session.frame()));
    let input = play(&mut r, &mut load);
    assert_eq!(input.actions, vec![KeyAction::QuickLoad]);
    r.until("the save to load", 60, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 321.0).abs() < 1e-3)
    });
}

#[test]
fn an_act_comes_in_the_input_at_its_frame_and_the_player_does_it() {
    let mut r = boot();
    let mut scripted = ScriptedInput::new(Script::default());
    start_scripts(&mut r, &mut scripted);
    let at = r.session.frame() + 3;
    let mut scripted = script_of(|s| s.acts = vec![(at, Act::Torch), (at + 5, Act::Torch)]);
    let mut lit = Vec::new();
    for _ in 0..10 {
        let frame = r.session.frame();
        let input = scripted.drive(&mut r.session);
        let expected: &[Act] = if frame == at || frame == at + 5 {
            &[Act::Torch]
        } else {
            &[]
        };
        assert_eq!(input.acts, expected, "frame {frame}");
        lit.push(!r.step(&input).lighting.points.is_empty());
    }
    // On at its frame, off again five frames later.
    assert_eq!(
        lit,
        [
            false, false, false, true, true, true, true, true, false, false
        ]
    );
}

#[test]
fn an_act_is_not_lost_when_its_frame_was_not_driven() {
    let mut r = boot_from(500, |_| {});
    let mut scripted = script_of(|s| s.acts = vec![(100, Act::Torch)]);
    // The first call is at frame 500: the act is due, once.
    assert_eq!(scripted.drive(&mut r.session).acts, vec![Act::Torch]);
    assert!(scripted.drive(&mut r.session).is_empty());
}

#[test]
fn gifts_go_into_the_players_inventory_once_the_scripts_run() {
    let mut r = boot();
    let mut scripted = script_of(|s| {
        s.gifts = Gifts {
            give: vec![("Bottle".into(), 3)],
            ..Gifts::default()
        };
    });
    assert!(r.session.runtime().is_none());
    play(&mut r, &mut scripted);
    let bottle = gid(fx::BOTTLE_BASE);
    let end = std::time::Instant::now() + Duration::from_secs(60);
    let me = loop {
        assert!(std::time::Instant::now() < end, "the gift never came");
        play(&mut r, &mut scripted);
        if let Some(rt) = r.session.runtime() {
            let me = rt.player();
            if rt.item_count(me, bottle) > 0 {
                break me;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    for _ in 0..30 {
        play(&mut r, &mut scripted);
    }
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.item_count(me, bottle), 3, "given once, not every frame");
}

#[test]
fn a_door_at_a_frame_takes_the_player_through_the_nearest_load_door() {
    let mut r = boot();
    let mut scripted = ScriptedInput::new(Script::default());
    start_scripts(&mut r, &mut scripted);
    r.until("the cell's references", 30, |_, scene| {
        !scene.instances.is_empty()
    });
    assert_eq!(r.session.space(), SpaceKey::Interior(gid(fx::INN)));
    let at = r.session.frame() + 2;
    let mut scripted = script_of(|s| s.door_at = Some(at));
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while r.session.space() == SpaceKey::Interior(gid(fx::INN)) {
        assert!(std::time::Instant::now() < end, "never went through");
        play(&mut r, &mut scripted);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(r.session.frame() > at, "not before its frame");
}

#[test]
fn what_needs_the_menus_waits_for_them() {
    // Headless, the menus are off: the inventory and its keys never come
    // up, and the menu key stays in the script.
    let mut r = boot();
    let mut scripted = script_of(|s| {
        s.inventory_at = Some(0);
        s.ui_keys = vec![(0, sky_ui::UiKey::Tab, true)];
        s.ui_message = Some("hello".into());
    });
    start_scripts(&mut r, &mut scripted);
    for _ in 0..20 {
        assert!(play(&mut r, &mut scripted).is_empty());
    }
    assert!(!r.session.has_menus());
}

#[test]
fn a_setup_call_that_needs_the_scripts_says_not_yet() {
    let mut r = boot();
    let chest = gid(fx::INN_CHEST);
    assert!(!r.session.open_container(chest));
    assert!(!r.session.set_progression(Some(5), None));
    assert!(!r.session.give(&Gifts::default()));
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    assert!(r.session.set_progression(Some(5), None));
    assert_eq!(r.session.runtime().expect("runtime").player_level(), 5);
    assert!(r.session.open_container(chest));
}

#[test]
fn merged_input_keeps_the_players_first() {
    let mut a = Input::act(Act::Attack);
    a.merge(Input::act(Act::Torch));
    assert_eq!(a.acts, vec![Act::Attack, Act::Torch]);
    assert!(!a.is_empty());
}

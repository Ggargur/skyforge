//! The loading screen over a session ([`sky_game::loading`]): it comes for
//! a long wait only, the world stands still under it and input does
//! nothing. Headless and synthetic: the long wait is menus not loaded yet.

use std::sync::Arc;

use crate::common::{DT, boot, boot_from};
use sky_game::loading::SHOW_AFTER;
use sky_game::session::Input;
use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

#[test]
fn a_long_wait_brings_the_screen_and_the_world_and_the_input_wait_with_it() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&Input::press(KeyCode::F1));
    let vfs = Arc::new(Vfs::builder().build().expect("vfs"));
    let ui = UiLayer::stepped(
        UiAssets::from_vfs(vfs),
        None,
        (1280, 720),
        UiOptions::default(),
    );
    r.session.set_ui(ui);
    // Short of the delay the picture is as it was.
    let short = (SHOW_AFTER / DT) as usize - 2;
    for _ in 0..short {
        assert_eq!(r.step(&Input::default()).fade, 0.0);
        assert!(!r.session.loading_screen_up());
    }
    for _ in 0..4 {
        r.step(&Input::default());
    }
    assert!(r.session.loading_screen_up() && !r.session.has_menus());
    assert!(r.session.world_paused());
    let at = r.step(&Input::press(KeyCode::KeyW));
    assert_eq!(at.fade, 1.0, "the world is not seen under it");
    for _ in 0..10 {
        r.step(&Input::default());
    }
    assert_eq!(
        r.step(&Input::default()).camera.position,
        at.camera.position
    );
    r.step(&Input::press(KeyCode::F5));
    assert!(!r.save_path().exists(), "no key does anything");

    // The wait ends: the screen goes that frame, with no minimum time.
    while !r.session.ui_mut().expect("ui").load_next() {}
    assert!(r.session.has_menus());
    let view = r.step(&Input::default());
    assert!(!r.session.loading_screen_up() && !r.session.world_paused());
    assert_eq!(view.fade, 0.0);
}

#[test]
fn without_scripts_a_new_game_does_not_wait_for_ever() {
    let mut r = boot_from(0, |c| c.scripts = None);
    r.session.start_opening_when_ready();
    for _ in 0..120 {
        r.step(&Input::default());
    }
    assert!(!r.session.loading_screen_up());
}

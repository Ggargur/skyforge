//! Favourites ([`sky_game::favorites`]): the hotkeys in a running session,
//! the favourites menu's keys, and when they fire. No game data.

use std::sync::Arc;

use sky_game::controls::ControlMap;
use sky_game::session::Input;
use sky_game::ui::{KeyRoute, KeyRouter, MenuKeys, menu_key};
use sky_runtime::magic::HAND_RIGHT;
use sky_ui::UiKey;
use sky_world::item_fixture::*;
use winit::keyboard::KeyCode;

use crate::common::{Headless, boot_in};

fn booted() -> Headless {
    let world = items_world().expect("world");
    let mut r = boot_in(world, iid(ROOM), 0, |_| {});
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r
}

fn press(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
}

#[test]
fn a_hotkey_equips_puts_away_and_drinks() {
    let mut r = booted();
    let me = r.session.runtime().expect("runtime").player();
    let rt = r.session.runtime_mut().expect("runtime");
    for (form, n) in [(SWORD, 1), (CUIRASS, 1), (POTION, 2)] {
        rt.add_item(me, iid(form), n);
    }
    for (form, key) in [(SWORD, 0), (CUIRASS, 1), (POTION, 7)] {
        rt.toggle_favorite(iid(form));
        assert!(rt.assign_hotkey(iid(form), key));
    }
    let worn = |r: &Headless, form| {
        let rt = r.session.runtime().expect("runtime");
        rt.inventory(me).equipped.contains(&iid(form))
    };
    press(&mut r, KeyCode::Digit1);
    assert!(worn(&r, SWORD));
    let hand = r.session.runtime().expect("runtime").inventory(me).hands[HAND_RIGHT];
    assert_eq!(hand, Some(iid(SWORD)));
    press(&mut r, KeyCode::Digit1);
    assert!(!worn(&r, SWORD), "the second press puts it away");
    // The numeric keypad's keys are bound too.
    press(&mut r, KeyCode::Numpad2);
    assert!(worn(&r, CUIRASS));
    press(&mut r, KeyCode::Digit2);
    assert!(!worn(&r, CUIRASS));
    // A held key, repeating, presses once.
    r.step(&Input::press(KeyCode::Digit8));
    let mut again = Input::press(KeyCode::Digit8);
    again.keys[0].repeat = true;
    r.step(&again);
    r.step(&Input::release(KeyCode::Digit8));
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.item_count(me, iid(POTION)), 1, "one drunk");
    assert_eq!(rt.query_stat("Potions Used"), 1);
    press(&mut r, KeyCode::Digit8);
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.item_count(me, iid(POTION)), 0);
    assert!(!rt.is_favorite(iid(POTION)), "the last one drunk");
    assert_eq!(rt.hotkey_form(7), None);
    // An empty key does nothing.
    press(&mut r, KeyCode::Digit5);
}

#[test]
fn the_dead_use_no_hotkey_and_a_load_brings_the_favourites_back() {
    let mut r = booted();
    let me = r.session.runtime().expect("runtime").player();
    let rt = r.session.runtime_mut().expect("runtime");
    rt.add_item(me, iid(SWORD), 1);
    rt.toggle_favorite(iid(SWORD));
    rt.assign_hotkey(iid(SWORD), 2);
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session
        .runtime_mut()
        .expect("runtime")
        .toggle_favorite(iid(SWORD));
    r.step(&Input::press(KeyCode::F9));
    r.until("the load", 30, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_favorite(iid(SWORD)))
    });
    assert_eq!(
        r.session.runtime().expect("runtime").hotkey_form(2),
        Some(iid(SWORD))
    );
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 0.0);
    r.until("the death", 10, |s, _| s.is_dead());
    press(&mut r, KeyCode::Digit3);
    let rt = r.session.runtime().expect("runtime");
    assert!(!rt.inventory(me).equipped.contains(&iid(SWORD)));
}

/// The favourites menu's keys: Q, Tab and Escape leave it, the hotkey
/// keys and F are its own, and while it is up no key is the game's.
#[test]
fn the_favourites_menus_keys_never_reach_the_game() {
    let map = Arc::new(ControlMap::default());
    let key = |c| menu_key(&map, MenuKeys::Favorites, c);
    assert_eq!(key(KeyCode::KeyQ), Some(UiKey::Escape));
    assert_eq!(key(KeyCode::Tab), Some(UiKey::Tab));
    assert_eq!(key(KeyCode::Escape), Some(UiKey::Escape));
    assert_eq!(key(KeyCode::KeyE), Some(UiKey::Enter));
    assert_eq!(key(KeyCode::KeyW), Some(UiKey::Up));
    assert_eq!(key(KeyCode::KeyF), Some(UiKey::Letter('f')));
    assert_eq!(key(KeyCode::Digit1), Some(UiKey::Letter('1')));
    assert_eq!(key(KeyCode::Numpad8), Some(UiKey::Letter('8')));
    assert_eq!(key(KeyCode::Digit9), None);
    let mut router = KeyRouter::new(map);
    router.set_menu(MenuKeys::Plain);
    // In another menu a digit goes nowhere, not to the game.
    assert_eq!(
        router.route(true, KeyCode::Digit1, true, false),
        KeyRoute::Dropped
    );
    // Held as the menu closes, it comes back as held: no press.
    assert_eq!(router.resume(false), [KeyCode::Digit1]);
}

//! The controls ([`sky_game::controls`], [`sky_game::keys`],
//! [`sky_game::buttons`]) on synthetic text; no game data.

use std::collections::HashSet;
use std::sync::Arc;

use sky_game::buttons::{Buttons, Held, Use, hand_use};
use sky_game::controls::{
    BOOK, ControlMap, ControlSettings, Device, GAMEPLAY, MENU_MODE, PointerGrab, wants_pointer,
};
use sky_game::keys::{Binds, KeyAction, apply_button, apply_key};
use sky_game::player::Act;
use sky_game::ui::{KeyRoute, KeyRouter, MenuKeys, menu_key};
use sky_render::MoveInput;
use sky_ui::UiKey;
use winit::keyboard::KeyCode;

/// A remapped file: activate on G, the hands on the keyboard too, a chord.
const REMAPPED: &str = "// 1st field: name\r\n\
//\t\t\r\n\
// Main Gameplay\r\n\
Forward\t\t\t0x17\t0xff\t0xff\t1\t1\t0\t0x801\r\n\
// a comment between two events\r\n\
Back\t0x1f\t0xff\t0xff\t1\t1\t0\t0x801\r\n\
Activate\t0x22\t0xff\t0x1000\t1\t1\t1\t0x804\r\n\
Right Attack/Block\t0x21\t0x0\t0x000a\t1\t1\t1\r\n\
Ready Weapon\t0x13\t0xff\t0x4000\t1\t1\t1\r\n\
Toggle POV\t0x1d+0x13\t0xff\t0x0080\t1\t1\t1\r\n\
Hotkey1\t0x02,0x4f\t0xff\t0x0004\t0\t0\t0\r\n\
\t\t\t\t\r\n\
// Menu Mode\r\n\
Accept\t!0,Activate\t!0,Activate\t0x1000\t0\t0\t0\t0x8\r\n\
Cancel\t!0,Ready Weapon,!0,Hotkey1\t0xff\t0x2000\t0\t0\t0\t0x8\r\n\
Up\t!0,Forward\t!0,Forward\t0x0001\t0\t0\t0\t0x8\r\n";

fn remapped() -> ControlMap {
    ControlMap::parse(REMAPPED).or_defaults()
}

fn keys(map: &ControlMap, context: usize, event: &str) -> Vec<Vec<u16>> {
    map.context(context)
        .iter()
        .find(|b| b.event == event)
        .map(|b| b.keyboard.clone())
        .unwrap_or_default()
}

#[test]
fn the_file_reads_contexts_alternatives_chords_and_references() {
    let map = ControlMap::parse(REMAPPED);
    assert_eq!(map.contexts.len(), 2);
    assert_eq!(map.context(GAMEPLAY).len(), 7, "comments do not split it");
    assert_eq!(keys(&map, GAMEPLAY, "Hotkey1"), [vec![0x02], vec![0x4f]]);
    assert_eq!(keys(&map, GAMEPLAY, "Toggle POV"), [vec![0x1d, 0x13]]);
    assert_eq!(keys(&map, MENU_MODE, "Accept"), [vec![0x22]]);
    assert_eq!(
        keys(&map, MENU_MODE, "Cancel"),
        [vec![0x13], vec![0x02], vec![0x4f]]
    );
    let attack = &map.context(GAMEPLAY)[3];
    assert_eq!(attack.mouse, [vec![0]]);
    assert_eq!(attack.gamepad, [vec![0x0a]]);
    assert_eq!(attack.remappable, [true; 3]);
    assert_eq!(map.context(GAMEPLAY)[0].group, 0x801);
}

#[test]
fn a_context_the_file_does_not_reach_is_the_defaults() {
    let map = remapped();
    assert_eq!(map.context(BOOK), ControlMap::default().context(BOOK));
    assert_eq!(keys(&map, GAMEPLAY, "Activate"), [vec![0x22]]);
    // Nothing to play with: all of it.
    for text in [
        "",
        "// only a comment\n",
        "Forward\t0xff\t0xff\t0xff\n",
        "x",
    ] {
        assert_eq!(
            ControlMap::parse(text).or_defaults(),
            ControlMap::default(),
            "{text:?}"
        );
    }
}

#[test]
fn hostile_and_truncated_files_stay_small() {
    // Cut anywhere.
    for n in 0..REMAPPED.len() {
        if let Some(text) = REMAPPED.get(..n) {
            let _ = ControlMap::parse(text).or_defaults();
        }
    }
    let many = "0x1,".repeat(10_000);
    let refs = "!0,A,".repeat(10_000);
    let chord = "0x1+".repeat(10_000);
    let line = format!("A\t{many}\t{refs}\t{chord}\t1\t1\t1\tzz\n");
    let map = ControlMap::parse(&line.repeat(20));
    for b in map.contexts.iter().flatten() {
        assert!(b.keyboard.len() <= 16 && b.mouse.len() <= 16 && b.gamepad.len() <= 16);
    }
    let contexts = ControlMap::parse(&"A\t0x1\t0xff\t0xff\n\n".repeat(100_000));
    assert!(contexts.contexts.len() <= 64);
    let events = ControlMap::parse(&"A\t0x1\t0xff\t0xff\n".repeat(100_000));
    assert!(events.context(0).len() <= 256);
    // Junk codes and references to nothing are unbound.
    let junk = ControlMap::parse("A\t!7,B,!0,C,!x,D,!\t0xzz\t999999999\n");
    assert!(junk.context(0)[0].keyboard.is_empty());
    assert!(junk.context(0)[0].mouse.is_empty());
}

#[test]
fn a_chord_wins_over_its_last_key_alone() {
    let map = remapped();
    let held: HashSet<u16> = [0x1d].into();
    assert_eq!(
        map.event(GAMEPLAY, Device::Keyboard, 0x13, &held),
        Some("Toggle POV")
    );
    assert_eq!(
        map.event(GAMEPLAY, Device::Keyboard, 0x13, &HashSet::new()),
        Some("Ready Weapon")
    );
    let mut binds = Binds::new(Arc::new(map));
    let mut i = MoveInput::default();
    let mut press = |c| apply_key(&mut binds, &mut i, c, true, false, true);
    assert_eq!(press(KeyCode::ControlLeft), KeyAction::None, "unbound here");
    assert_eq!(press(KeyCode::KeyR), KeyAction::TogglePov);
}

#[test]
fn the_game_acts_by_the_files_keys() {
    let mut binds = Binds::new(Arc::new(remapped()));
    let mut i = MoveInput::default();
    let mut key = |c, down| apply_key(&mut binds, &mut i, c, down, false, true);
    assert_eq!(key(KeyCode::KeyG, true), KeyAction::Activate);
    assert_eq!(key(KeyCode::KeyE, true), KeyAction::None);
    let button = |down| KeyAction::Button { left: false, down };
    assert_eq!(key(KeyCode::KeyF, true), button(true));
    assert_eq!(key(KeyCode::KeyF, false), button(false));
    assert_eq!(key(KeyCode::KeyI, true), KeyAction::Steer);
    assert!(i.forward);
}

#[test]
fn the_default_keys_are_the_games() {
    let mut binds = Binds::default();
    let mut i = MoveInput::default();
    let mut press = |c| apply_key(&mut binds, &mut i, c, true, false, true);
    for (code, action) in [
        (KeyCode::KeyE, KeyAction::Activate),
        (KeyCode::KeyR, KeyAction::Ready),
        (KeyCode::Tab, KeyAction::Tween),
        (KeyCode::KeyF, KeyAction::TogglePov),
        (KeyCode::Space, KeyAction::Jump),
        (KeyCode::ControlLeft, KeyAction::Sneak),
        (KeyCode::KeyZ, KeyAction::Shout(true)),
        (KeyCode::CapsLock, KeyAction::ToggleWalk),
        (KeyCode::KeyC, KeyAction::AutoMove),
        (KeyCode::F5, KeyAction::QuickSave),
        (KeyCode::F9, KeyAction::QuickLoad),
        (KeyCode::KeyI, KeyAction::Inventory),
        (KeyCode::KeyP, KeyAction::Magic),
        (KeyCode::Slash, KeyAction::Skills),
        (KeyCode::Escape, KeyAction::Pause),
        (KeyCode::KeyJ, KeyAction::Journal),
        (KeyCode::KeyM, KeyAction::Map),
        (KeyCode::F1, KeyAction::ToggleFly),
        (KeyCode::F2, KeyAction::ToggleTorch),
        (KeyCode::F3, KeyAction::NextWeapon),
        (KeyCode::F4, KeyAction::NextSpell),
        (KeyCode::F6, KeyAction::PowerAttack),
        (KeyCode::F7, KeyAction::DualAttack { power: false }),
        (KeyCode::F8, KeyAction::DualAttack { power: true }),
        (KeyCode::KeyQ, KeyAction::Favorites),
        (KeyCode::KeyT, KeyAction::Wait),
        (KeyCode::Digit1, KeyAction::Hotkey(0)),
        (KeyCode::Numpad8, KeyAction::Hotkey(7)),
    ] {
        assert_eq!(press(code), action, "{code:?}");
    }
}

#[test]
fn held_events_follow_the_keys_and_let_go_together() {
    let mut binds = Binds::default();
    let mut i = MoveInput::default();
    apply_key(&mut binds, &mut i, KeyCode::AltLeft, true, false, true);
    assert!(i.fast, "sprint is left Alt");
    apply_key(&mut binds, &mut i, KeyCode::ShiftLeft, true, false, true);
    apply_key(&mut binds, &mut i, KeyCode::AltLeft, false, false, true);
    assert!(!i.fast, "walking, Shift is not the sprint");
    let press = apply_button(&mut binds, &mut i, 1, true, true);
    assert_eq!(
        press,
        KeyAction::Button {
            left: true,
            down: true
        }
    );
    apply_key(&mut binds, &mut i, KeyCode::KeyZ, true, false, true);
    assert_eq!(
        binds.release_all(),
        [KeyAction::LetGo, KeyAction::Shout(false)]
    );
    assert!(binds.release_all().is_empty());
    // What comes up afterwards asks nothing: a press the menu had, too.
    assert_eq!(
        apply_button(&mut binds, &mut i, 1, false, true),
        KeyAction::None
    );
    assert_eq!(
        apply_key(&mut binds, &mut i, KeyCode::KeyZ, false, false, true),
        KeyAction::None
    );
    // A key held through a menu comes back as held, not as pressed.
    assert_eq!(
        apply_key(&mut binds, &mut i, KeyCode::KeyR, true, true, true),
        KeyAction::None
    );
}

#[test]
fn menus_take_their_keys_from_the_file() {
    let map = Arc::new(remapped());
    let plain = |c| menu_key(&map, MenuKeys::Plain, c);
    assert_eq!(plain(KeyCode::KeyG), Some(UiKey::Enter), "accept");
    assert_eq!(plain(KeyCode::KeyE), None);
    assert_eq!(plain(KeyCode::KeyR), Some(UiKey::Letter('r')), "item menus");
    assert_eq!(plain(KeyCode::Digit1), Some(UiKey::Escape), "cancel");
    assert_eq!(plain(KeyCode::KeyI), Some(UiKey::Up));
    assert_eq!(plain(KeyCode::Escape), Some(UiKey::Escape));
    let d = ControlMap::default();
    // The quick keys, which also leave their menus.
    let item = |c| menu_key(&d, MenuKeys::Plain, c);
    assert_eq!(item(KeyCode::KeyI), Some(UiKey::Letter('i')));
    assert_eq!(item(KeyCode::KeyP), Some(UiKey::Letter('p')));
    let book = |c| menu_key(&d, MenuKeys::Book, c);
    assert_eq!(book(KeyCode::KeyA), Some(UiKey::Left));
    assert_eq!(book(KeyCode::KeyD), Some(UiKey::Right));
    assert_eq!(book(KeyCode::KeyE), Some(UiKey::Enter));
    let lock = |c| menu_key(&d, MenuKeys::Lockpicking, c);
    assert_eq!(lock(KeyCode::KeyW), Some(UiKey::Letter('a')));
    assert_eq!(lock(KeyCode::KeyD), Some(UiKey::Letter('d')));
    assert_eq!(lock(KeyCode::ArrowLeft), Some(UiKey::Left));
    // The router gives a key's release as its press.
    let mut r = KeyRouter::new(Arc::clone(&map));
    r.set_menu(MenuKeys::Plain);
    assert_eq!(
        r.route(true, KeyCode::KeyI, true, false),
        KeyRoute::Menu(UiKey::Up)
    );
    r.set_menu(MenuKeys::Book);
    assert_eq!(
        r.route(true, KeyCode::KeyI, false, false),
        KeyRoute::Menu(UiKey::Up)
    );
}

fn held() -> Held {
    Held::default()
}

#[test]
fn what_the_hands_hold_chooses_attack_or_block() {
    let block = Use::Hold {
        press: Act::Block,
        release: Act::Unblock,
    };
    let swing = Use::Swing {
        tap: Act::Attack,
        power: Some(Act::Power),
    };
    let weapon = Held {
        weapon: true,
        ..held()
    };
    // The right hand's button.
    for h in [held(), weapon] {
        assert_eq!(hand_use(false, h), swing);
    }
    let bow = Held {
        bow: true,
        ..held()
    };
    assert_eq!(
        hand_use(false, bow),
        Use::Hold {
            press: Act::Draw,
            release: Act::Loose
        }
    );
    let spell = Held {
        casts_right: true,
        ..held()
    };
    assert_eq!(
        hand_use(false, spell),
        Use::Hold {
            press: Act::Cast,
            release: Act::Release
        }
    );
    // The left hand's: what blocks.
    let shield = Held {
        shield: true,
        ..held()
    };
    let torch = Held {
        torch: true,
        ..held()
    };
    let two = Held {
        weapon: true,
        two_handed: true,
        ..held()
    };
    let shield_and_spell = Held {
        casts_right: true,
        ..shield
    };
    for h in [weapon, shield, torch, two, bow, shield_and_spell] {
        assert_eq!(hand_use(true, h), block, "{h:?}");
    }
    let dual = Held {
        weapon: true,
        dual: true,
        ..held()
    };
    assert_eq!(
        hand_use(true, dual),
        Use::Swing {
            tap: Act::Left,
            power: None
        }
    );
    let left_spell = Held {
        spell_left: true,
        ..weapon
    };
    assert_eq!(
        hand_use(true, left_spell),
        Use::Hold {
            press: Act::CastLeft,
            release: Act::ReleaseLeft
        }
    );
    assert_eq!(hand_use(true, held()), swing, "the left fist");
    // Beside a spell in the right hand the empty left one punches.
    let fist = Use::Swing {
        tap: Act::Left,
        power: None,
    };
    assert_eq!(hand_use(true, spell), fist);
}

#[test]
fn a_button_taps_holds_and_lets_go() {
    let weapon = Held {
        weapon: true,
        ..held()
    };
    let mut b = Buttons::default();
    assert_eq!(b.press(false, weapon, false), Some(Act::Ready));
    assert_eq!(b.release(false), None);
    assert_eq!(b.press(false, weapon, true), None);
    assert!(b.tick(0.2, 0.3).is_empty());
    assert_eq!(b.release(false), Some(Act::Attack));
    b.press(false, weapon, true);
    b.tick(0.2, 0.3);
    assert_eq!(b.tick(0.2, 0.3), [Act::Power]);
    assert_eq!(b.release(false), None);
    // A block ends with the button, or when everything lets go.
    assert_eq!(b.press(true, weapon, true), Some(Act::Block));
    b.press(false, weapon, true);
    assert_eq!(b.let_go(), [Act::Unblock], "the swing is dropped");
    assert_eq!(b.release(true), None);
    b.press(true, weapon, true);
    b.clear();
    assert_eq!(b.release(true), None, "a load forgets it");
}

#[test]
fn both_buttons_of_a_dual_wielder_swing_both() {
    let dual = Held {
        weapon: true,
        dual: true,
        ..held()
    };
    let mut b = Buttons::default();
    b.press(false, dual, true);
    b.press(true, dual, true);
    assert_eq!(b.release(true), Some(Act::Dual));
    assert_eq!(b.release(false), None);
    b.press(false, dual, true);
    b.press(true, dual, true);
    assert_eq!(b.tick(0.4, 0.3), [Act::DualPower]);
}

#[test]
fn the_settings_come_from_the_controls_section() {
    let d = ControlSettings::default();
    let s = ControlSettings::from_ini(
        "[General]\nbInvertYValues=1\n[controls]\nfMouseHeadingSensitivity=0.05 ; faster\n\
         bAlwaysRunByDefault=0\nfInitialPowerAttackDelay=0.5\n",
    );
    assert!(!s.invert_y && !s.always_run);
    assert_eq!((s.sensitivity, s.power_attack_delay), (0.05, 0.5));
    let bad = ControlSettings::from_ini(
        "[Controls]\nfMouseHeadingSensitivity=inf\nfInitialPowerAttackDelay=-1\nbInvertYValues=x\n",
    );
    assert_eq!(bad, d);
}

#[test]
fn the_pointer_is_held_only_in_the_game_with_no_menu() {
    assert!(wants_pointer(true, true, false, false));
    assert!(wants_pointer(true, true, true, true), "lockpicking");
    assert!(!wants_pointer(true, true, true, false), "a menu");
    assert!(!wants_pointer(false, true, false, false), "no focus");
    assert!(!wants_pointer(true, false, false, false), "loading");
    let mut g = PointerGrab::default();
    assert!(!g.takes_motion());
    assert_eq!(g.update(true), Some(true));
    assert_eq!(g.update(true), None);
    assert!(!g.takes_motion(), "the first may jump");
    assert!(g.takes_motion());
    assert_eq!(g.update(false), Some(false));
    assert!(!g.takes_motion(), "looking stops at once");
    g.update(true);
    assert!(g.failed(), "logged once");
    assert_eq!(g.update(true), Some(true), "asked again");
    assert!(!g.failed());
}

#[test]
fn motion_while_the_game_loads_does_not_turn_the_view() {
    let mut g = PointerGrab::default();
    assert!(!g.motion_counts(false), "no pointer held: dropped");
    assert!(g.motion_counts(true), "the mesh viewer's button does it");
    g.update(true);
    assert!(!g.motion_counts(false), "the first may jump");
    assert!(g.motion_counts(false));
}

//! The viewer's side of the menus (`sky_ui`): the HUD's state from the
//! game, Papyrus `Debug` messages to the menus, and which keys a menu
//! takes from the game.

use std::collections::HashSet;

use sky_runtime::{Message, Runtime};
use sky_ui::{CrosshairTarget, HudState, UiKey, heading_from_yaw};
use winit::keyboard::KeyCode;

/// The HUD's state: the player's health, magicka and stamina from the
/// runtime's actor values (full without scripts), the camera's heading
/// and the crosshair's activate prompt.
pub fn hud_state(runtime: Option<&Runtime>, yaw: f32, prompt: Option<&str>) -> HudState {
    let av = |name: &str| {
        runtime
            .and_then(|rt| rt.actor_value_percentage(rt.player(), name))
            .unwrap_or(1.0)
    };
    HudState {
        health: av("Health"),
        magicka: av("Magicka"),
        stamina: av("Stamina"),
        heading: heading_from_yaw(yaw),
        crosshair: prompt.map(|p| CrosshairTarget {
            text: p.to_string(),
        }),
    }
}

/// What scripts asked the menus to show.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UiMessages {
    /// `Debug.Notification` lines, in order.
    pub notifications: Vec<String>,
    /// `Debug.MessageBox` texts, in order.
    pub message_boxes: Vec<String>,
}

/// Splits the runtime's `Debug` messages into what the menus show;
/// traces and the rest stay out.
pub fn ui_messages(messages: Vec<Message>) -> UiMessages {
    let mut out = UiMessages::default();
    for m in messages {
        match m {
            Message::Notification(t) => out.notifications.push(t),
            Message::MessageBox(t) => out.message_boxes.push(t),
            _ => {}
        }
    }
    out
}

/// The menu key for a keyboard key, when a menu takes the keyboard.
pub fn ui_key(code: KeyCode) -> Option<UiKey> {
    Some(match code {
        KeyCode::Enter | KeyCode::NumpadEnter => UiKey::Enter,
        KeyCode::Escape => UiKey::Escape,
        KeyCode::Tab => UiKey::Tab,
        KeyCode::Space => UiKey::Space,
        KeyCode::ArrowUp => UiKey::Up,
        KeyCode::ArrowDown => UiKey::Down,
        KeyCode::ArrowLeft => UiKey::Left,
        KeyCode::ArrowRight => UiKey::Right,
        KeyCode::KeyE => UiKey::Letter('e'),
        KeyCode::KeyY => UiKey::Letter('y'),
        KeyCode::KeyN => UiKey::Letter('n'),
        // The item menus': drop or take all, favourite, leave.
        KeyCode::KeyR => UiKey::Letter('r'),
        KeyCode::KeyF => UiKey::Letter('f'),
        KeyCode::KeyI => UiKey::Letter('i'),
        _ => return None,
    })
}

/// Where a key goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRoute {
    /// To the game (movement and actions).
    Game,
    /// To the open menu.
    Menu(UiKey),
    /// Nowhere: a menu is open and does not use it.
    Dropped,
}

/// Where keys go while menus open and close.
///
/// A menu that takes input (the message box) gets the presses of the
/// keys it knows and the game none. A key pressed for a menu belongs to
/// it until released: its repeats and its release never reach the game,
/// even once the menu has closed (holding Escape on the last box does not
/// also quit), and repeats never reach the menu either (holding Enter
/// answers one box, not every queued one).
#[derive(Debug, Default)]
pub struct KeyRouter {
    held: HashSet<KeyCode>,
}

impl KeyRouter {
    pub fn route(
        &mut self,
        menu_open: bool,
        code: KeyCode,
        pressed: bool,
        repeat: bool,
    ) -> KeyRoute {
        if self.held.contains(&code) {
            if pressed {
                return KeyRoute::Dropped;
            }
            self.held.remove(&code);
            return match ui_key(code) {
                Some(k) if menu_open => KeyRoute::Menu(k),
                _ => KeyRoute::Dropped,
            };
        }
        if !menu_open {
            return KeyRoute::Game;
        }
        if !pressed || repeat {
            // Released or repeating keys pressed before the menu opened.
            return KeyRoute::Dropped;
        }
        self.held.insert(code);
        ui_key(code).map_or(KeyRoute::Dropped, KeyRoute::Menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_state_without_scripts_has_full_meters() {
        let s = hud_state(None, std::f32::consts::FRAC_PI_2, Some("Open Door"));
        assert_eq!((s.health, s.magicka, s.stamina), (1.0, 1.0, 1.0));
        assert!(s.heading.abs() < 1e-3, "facing +Y is north");
        assert_eq!(s.crosshair.unwrap().text, "Open Door");
        assert_eq!(hud_state(None, 0.0, None).crosshair, None);
    }

    #[test]
    fn only_notifications_and_message_boxes_reach_the_menus() {
        let m = ui_messages(vec![
            Message::Trace {
                text: "trace".into(),
                severity: 0,
            },
            Message::Notification("one".into()),
            Message::MessageBox("box".into()),
            Message::Notification("two".into()),
        ]);
        assert_eq!(m.notifications, vec!["one", "two"]);
        assert_eq!(m.message_boxes, vec!["box"]);
    }

    #[test]
    fn the_item_menus_keys_reach_an_open_menu() {
        let mut r = KeyRouter::default();
        for (code, c) in [
            (KeyCode::KeyR, 'r'),
            (KeyCode::KeyF, 'f'),
            (KeyCode::KeyI, 'i'),
        ] {
            assert_eq!(
                r.route(true, code, true, false),
                KeyRoute::Menu(UiKey::Letter(c))
            );
            r.route(true, code, false, false);
        }
        // Without a menu they stay the game's (I opens the inventory).
        assert_eq!(r.route(false, KeyCode::KeyI, true, false), KeyRoute::Game);
    }

    #[test]
    fn an_open_menu_takes_the_keys_from_the_game() {
        let mut r = KeyRouter::default();
        assert_eq!(r.route(false, KeyCode::KeyW, true, false), KeyRoute::Game);
        assert_eq!(r.route(false, KeyCode::Escape, true, false), KeyRoute::Game);
        assert_eq!(
            r.route(false, KeyCode::Escape, false, false),
            KeyRoute::Game
        );
        assert_eq!(
            r.route(true, KeyCode::Enter, true, false),
            KeyRoute::Menu(UiKey::Enter)
        );
        assert_eq!(
            r.route(true, KeyCode::Enter, false, false),
            KeyRoute::Menu(UiKey::Enter)
        );
        assert_eq!(r.route(true, KeyCode::KeyW, true, false), KeyRoute::Dropped);
        assert_eq!(
            r.route(true, KeyCode::KeyW, false, false),
            KeyRoute::Dropped
        );
        assert_eq!(r.route(false, KeyCode::KeyW, true, false), KeyRoute::Game);
    }

    #[test]
    fn held_enter_answers_one_box_not_every_queued_one() {
        let mut r = KeyRouter::default();
        assert_eq!(
            r.route(true, KeyCode::Enter, true, false),
            KeyRoute::Menu(UiKey::Enter)
        );
        for _ in 0..10 {
            assert_eq!(r.route(true, KeyCode::Enter, true, true), KeyRoute::Dropped);
        }
        assert_eq!(
            r.route(true, KeyCode::Enter, false, false),
            KeyRoute::Menu(UiKey::Enter)
        );
        // The next press answers the next box.
        assert_eq!(
            r.route(true, KeyCode::Enter, true, false),
            KeyRoute::Menu(UiKey::Enter)
        );
    }

    #[test]
    fn the_key_that_closed_the_last_box_stays_out_of_the_game_until_released() {
        let mut r = KeyRouter::default();
        assert_eq!(
            r.route(true, KeyCode::Escape, true, false),
            KeyRoute::Menu(UiKey::Escape)
        );
        // The box closed; Escape is still held and repeating.
        for _ in 0..10 {
            assert_eq!(
                r.route(false, KeyCode::Escape, true, true),
                KeyRoute::Dropped
            );
        }
        assert_eq!(
            r.route(false, KeyCode::Escape, false, false),
            KeyRoute::Dropped
        );
        // A new press is the game's again (Escape quits the viewer).
        assert_eq!(r.route(false, KeyCode::Escape, true, false), KeyRoute::Game);
    }

    #[test]
    fn repeats_of_a_key_held_since_before_the_menu_are_dropped() {
        let mut r = KeyRouter::default();
        assert_eq!(r.route(false, KeyCode::Enter, true, false), KeyRoute::Game);
        assert_eq!(r.route(true, KeyCode::Enter, true, true), KeyRoute::Dropped);
        assert_eq!(
            r.route(true, KeyCode::Enter, false, false),
            KeyRoute::Dropped
        );
    }
}

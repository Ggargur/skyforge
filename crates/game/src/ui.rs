//! The viewer's side of the menus (`sky_ui`): the HUD's state from the
//! game, Papyrus `Debug` messages to the menus, and which keys a menu
//! takes from the game.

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

/// A menu that takes input (the message box) gets every key it knows and
/// the game none; with no such menu open the game gets them all.
pub fn route_key(menu_open: bool, code: KeyCode) -> KeyRoute {
    if !menu_open {
        return KeyRoute::Game;
    }
    ui_key(code).map_or(KeyRoute::Dropped, KeyRoute::Menu)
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
    fn an_open_menu_takes_the_keys_from_the_game() {
        assert_eq!(route_key(false, KeyCode::KeyW), KeyRoute::Game);
        assert_eq!(route_key(false, KeyCode::Escape), KeyRoute::Game);
        assert_eq!(
            route_key(true, KeyCode::Escape),
            KeyRoute::Menu(UiKey::Escape)
        );
        assert_eq!(
            route_key(true, KeyCode::Enter),
            KeyRoute::Menu(UiKey::Enter)
        );
        assert_eq!(route_key(true, KeyCode::KeyW), KeyRoute::Dropped);
    }
}

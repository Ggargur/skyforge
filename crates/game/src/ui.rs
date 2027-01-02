//! The viewer's side of the menus (`sky_ui`): the HUD's state from the
//! game, Papyrus `Debug` messages to the menus, and which keys a menu
//! takes from the game.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_runtime::{Message, QuestNotice, Runtime};
use sky_ui::{CrosshairTarget, HudState, SurvivalHud, UiKey, heading_from_yaw};
use winit::keyboard::KeyCode;

use crate::controls::{
    BOOK, ControlMap, Device, FAVORITES_MENU, GAMEPLAY, ITEM_MENU, LOCKPICKING, MAP_MENU,
    MENU_MODE, scan_code,
};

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
        markers: Vec::new(),
        mode: None,
        filmed: false,
        stealth: None,
        survival: runtime
            .and_then(Runtime::survival_mode)
            .filter(|m| m.running)
            .map(|m| SurvivalHud {
                temperature: m.temperature,
                cold: m.cold,
                hunger: m.hunger,
                exhaustion: m.exhaustion,
            }),
    }
}

/// What scripts asked the menus to show.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UiMessages {
    /// `Debug.Notification` lines, in order.
    pub notifications: Vec<String>,
    /// `Debug.MessageBox` texts, in order.
    pub message_boxes: Vec<String>,
    /// Game settings whose text is to be shown, in order.
    pub settings: Vec<&'static str>,
    /// The help messages asked for and reset, in order.
    pub help: Vec<Message>,
    /// `Message.Show` of messages that are not boxes, in order.
    pub shown: Vec<Message>,
    /// Game settings that name a form, as their setting and the form.
    pub settings_of: Vec<(&'static str, GlobalFormId)>,
    /// The quests' news, in order.
    pub quests: Vec<QuestNotice>,
}

/// The sound descriptor a movie of the HUD names, of the quest updates
/// (`SNDR` editor ids of `Skyrim.esm`).
pub fn hud_sound(name: &str) -> Option<GlobalFormId> {
    let id = match name {
        "UIQuestNew" => 0x3C7D0,
        "UIQuestComplete" => 0x3D127,
        "UIObjectiveNew" => 0xBEE60,
        "UIObjectiveFade" => 0xBEE61,
        _ => return None,
    };
    Some(GlobalFormId::new(0, id))
}

/// Splits the runtime's `Debug` messages into what the menus show;
/// traces and the rest stay out.
pub fn ui_messages(messages: Vec<Message>) -> UiMessages {
    let mut out = UiMessages::default();
    for m in messages {
        match m {
            Message::Notification(t) => out.notifications.push(t),
            Message::MessageBox(t) => out.message_boxes.push(t),
            Message::Setting(name) => out.settings.push(name),
            Message::SettingOf(name, form) => out.settings_of.push((name, form)),
            m @ Message::Shown { .. } => out.shown.push(m),
            Message::Quest(n) => out.quests.push(n),
            m @ (Message::Help { .. } | Message::ResetHelp(_)) => out.help.push(m),
            _ => {}
        }
    }
    out
}

/// Which menus' bindings the keys are read by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MenuKeys {
    /// Every menu but those below.
    #[default]
    Plain,
    Book,
    Lockpicking,
    Favorites,
    Map,
}

/// The menu key for a keyboard key, when a menu takes the keyboard: the
/// keys the movies know by themselves (Enter, Escape, Tab, Space, the
/// arrows, the text field's) are those; the rest go by `controlmap.txt`'s
/// menu contexts.
pub fn menu_key(map: &ControlMap, menu: MenuKeys, code: KeyCode) -> Option<UiKey> {
    let named = match code {
        KeyCode::Enter | KeyCode::NumpadEnter => Some(UiKey::Enter),
        KeyCode::Escape => Some(UiKey::Escape),
        KeyCode::Tab => Some(UiKey::Tab),
        KeyCode::Space => Some(UiKey::Space),
        KeyCode::ArrowUp => Some(UiKey::Up),
        KeyCode::ArrowDown => Some(UiKey::Down),
        KeyCode::ArrowLeft => Some(UiKey::Left),
        KeyCode::ArrowRight => Some(UiKey::Right),
        // The text field of a menu (an enchanted item's name).
        KeyCode::Backspace => Some(UiKey::Backspace),
        KeyCode::Delete => Some(UiKey::Delete),
        // Yes and no: not in the file.
        KeyCode::KeyY => Some(UiKey::Letter('y')),
        KeyCode::KeyN => Some(UiKey::Letter('n')),
        _ => None,
    };
    if named.is_some() {
        return named;
    }
    let scan = scan_code(code)?;
    let bound = |context, event| map.binds(context, Device::Keyboard, scan, event);
    match menu {
        MenuKeys::Lockpicking => {
            // The lockpicking menu's: `a` and `d` turn the lock.
            if bound(LOCKPICKING, "RotateLock") {
                let right = bound(GAMEPLAY, "Strafe Right");
                return Some(UiKey::Letter(if right { 'd' } else { 'a' }));
            }
        }
        MenuKeys::Book => {
            if bound(BOOK, "PrevPage") {
                return Some(UiKey::Left);
            }
            if bound(BOOK, "NextPage") {
                return Some(UiKey::Right);
            }
        }
        MenuKeys::Favorites => {
            // Q, the menu's own key, leaves it (its context's "Cancel");
            // the hotkeys are the gameplay ones.
            const HOTKEYS: [(&str, char); 8] = [
                ("Hotkey1", '1'),
                ("Hotkey2", '2'),
                ("Hotkey3", '3'),
                ("Hotkey4", '4'),
                ("Hotkey5", '5'),
                ("Hotkey6", '6'),
                ("Hotkey7", '7'),
                ("Hotkey8", '8'),
            ];
            for (event, digit) in HOTKEYS {
                if bound(GAMEPLAY, event) {
                    return Some(UiKey::Letter(digit));
                }
            }
            if bound(ITEM_MENU, "YButton") {
                return Some(UiKey::Letter('f'));
            }
            if bound(ITEM_MENU, "LeftEquip") {
                return Some(UiKey::Letter('q'));
            }
            return [
                ("Cancel", UiKey::Escape),
                ("Accept", UiKey::Enter),
                ("Up", UiKey::Up),
                ("Down", UiKey::Down),
            ]
            .into_iter()
            .find_map(|(event, key)| bound(FAVORITES_MENU, event).then_some(key));
        }
        MenuKeys::Map => {
            // E goes to the player, P places the marker.
            if bound(MAP_MENU, "PlayerPosition") {
                return Some(UiKey::Letter('e'));
            }
            if bound(MAP_MENU, "PlacePlayerMarker") {
                return Some(UiKey::Letter('p'));
            }
            if bound(MAP_MENU, "LocalMap") {
                return Some(UiKey::Letter('l'));
            }
            if bound(GAMEPLAY, "Quick Map") {
                return Some(UiKey::Letter('m'));
            }
            if bound(GAMEPLAY, "Journal") {
                return Some(UiKey::Letter('j'));
            }
        }
        MenuKeys::Plain => {
            // The item menus': drop or take all, favourite, leave.
            if bound(ITEM_MENU, "XButton") {
                return Some(UiKey::Letter('r'));
            }
            if bound(ITEM_MENU, "YButton") {
                return Some(UiKey::Letter('f'));
            }
            if bound(GAMEPLAY, "Quick Inventory") {
                return Some(UiKey::Letter('i'));
            }
            if bound(GAMEPLAY, "Quick Magic") {
                return Some(UiKey::Letter('p'));
            }
            // The magic menu's hands, when keys are bound to them (none
            // by default: E and Enter are the right hand).
            if bound(ITEM_MENU, "LeftEquip") {
                return Some(UiKey::Letter('q'));
            }
            if bound(ITEM_MENU, "RightEquip") {
                return Some(UiKey::Enter);
            }
            // It closes the world map, which it opens.
            if bound(GAMEPLAY, "Quick Map") {
                return Some(UiKey::Letter('m'));
            }
            // It closes the journal, which it opens.
            if bound(GAMEPLAY, "Journal") {
                return Some(UiKey::Letter('j'));
            }
            // The journal's "X Delete" on a save: not in the file.
            if code == KeyCode::KeyX {
                return Some(UiKey::Letter('x'));
            }
        }
    }
    [
        ("Accept", UiKey::Enter),
        ("Cancel", UiKey::Escape),
        ("Up", UiKey::Up),
        ("Down", UiKey::Down),
        ("Left", UiKey::Left),
        ("Right", UiKey::Right),
    ]
    .into_iter()
    .find_map(|(event, key)| bound(MENU_MODE, event).then_some(key))
}

/// `FRAME:KEY` of `--ui-key-at`: a menu key pressed at a presented frame
/// (for smoke runs): `tab`, `escape`, `enter`, `space`, the arrows
/// (`up`, `down`, `left`, `right`) or a letter.
pub fn parse_ui_key_at(s: &str) -> Result<(u64, UiKey), String> {
    let (frame, key) = s
        .split_once(':')
        .ok_or_else(|| format!("`{s}`: expected FRAME:KEY"))?;
    let frame = frame
        .trim()
        .parse()
        .map_err(|_| format!("`{frame}`: not a frame number"))?;
    let key = key.trim().to_ascii_lowercase();
    let k = match key.as_str() {
        "tab" => UiKey::Tab,
        "escape" | "esc" => UiKey::Escape,
        "enter" => UiKey::Enter,
        "space" => UiKey::Space,
        "up" => UiKey::Up,
        "down" => UiKey::Down,
        "left" => UiKey::Left,
        "right" => UiKey::Right,
        l if l.len() == 1 && l.chars().all(|c| c.is_ascii_alphanumeric()) => {
            UiKey::Letter(l.chars().next().unwrap_or('a'))
        }
        _ => return Err(format!("`{key}`: not a menu key")),
    };
    Ok((frame, k))
}

/// The presses and releases of `--ui-key-at` keys by frame: each key
/// goes down at its frame and up two frames later (the last frame for a
/// key pressed at the end of the count).
pub fn ui_key_schedule(keys: &[(u64, UiKey)]) -> Vec<(u64, UiKey, bool)> {
    let mut v: Vec<(u64, UiKey, bool)> = keys
        .iter()
        .flat_map(|&(f, k)| [(f, k, true), (f.saturating_add(2), k, false)])
        .collect();
    v.sort_by_key(|k| k.0);
    v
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
///
/// A key the menu does not use (Alt) is the game's again once the menu
/// closes: held through the close, [`KeyRouter::resume`] gives it back.
/// So is a movement key, even one the menu took (W goes up its lists): the
/// player walks on without pressing it again, as in the original. A lost
/// focus forgets all of them ([`KeyRouter::focus_lost`]).
#[derive(Debug, Default)]
pub struct KeyRouter {
    /// Keys a menu took, until released, and as what.
    held: HashMap<KeyCode, Option<UiKey>>,
    /// Keys the menu does not use, down while it is open.
    waiting: HashSet<KeyCode>,
    /// Movement keys the menu took: in `held` too, until the menu closes.
    walking: HashSet<KeyCode>,
    map: Arc<ControlMap>,
    menu: MenuKeys,
}

impl KeyRouter {
    pub fn new(map: Arc<ControlMap>) -> KeyRouter {
        KeyRouter {
            map,
            ..KeyRouter::default()
        }
    }

    /// The menu that has the input now.
    pub fn set_menu(&mut self, menu: MenuKeys) {
        self.menu = menu;
    }

    /// `code` went to a menu as typed text: its release (and any repeat)
    /// belongs to the menu too, and does not reach the game.
    pub fn hold(&mut self, code: KeyCode) {
        self.waiting.remove(&code);
        self.walking.remove(&code);
        self.held.insert(code, menu_key(&self.map, self.menu, code));
    }

    /// `code` is taken by what is over the menus (the console): neither
    /// its repeats nor its release reach anything.
    pub fn swallow(&mut self, code: KeyCode) {
        self.waiting.remove(&code);
        self.walking.remove(&code);
        self.held.insert(code, None);
    }

    /// Whether `code` was taken and is not let go yet.
    pub fn holds(&self, code: KeyCode) -> bool {
        self.held.contains_key(&code)
    }

    /// `code` is down and unused: the game's once no menu is open
    /// ([`KeyRouter::resume`]).
    pub fn wait(&mut self, code: KeyCode) {
        self.waiting.insert(code);
    }

    /// The window lost the focus: no release may follow (Wayland sends
    /// none), so no key is held or waiting. The menu keys that were down:
    /// the caller tells the open menu they went up (a lock stops
    /// turning); a release that does come after is dropped.
    #[must_use]
    pub fn focus_lost(&mut self) -> Vec<UiKey> {
        self.waiting.clear();
        self.walking.clear();
        self.held.drain().filter_map(|(_, k)| k).collect()
    }

    /// Whether `code` is bound to a movement of the player.
    fn moves(&self, code: KeyCode) -> bool {
        scan_code(code).is_some_and(|scan| {
            ["Forward", "Back", "Strafe Left", "Strafe Right"]
                .iter()
                .any(|e| self.map.binds(GAMEPLAY, Device::Keyboard, scan, e))
        })
    }

    pub fn route(
        &mut self,
        menu_open: bool,
        code: KeyCode,
        pressed: bool,
        repeat: bool,
    ) -> KeyRoute {
        if let Some(&key) = self.held.get(&code) {
            if pressed {
                return KeyRoute::Dropped;
            }
            self.held.remove(&code);
            self.walking.remove(&code);
            return match key {
                Some(k) if menu_open => KeyRoute::Menu(k),
                _ => KeyRoute::Dropped,
            };
        }
        if !menu_open {
            self.waiting.remove(&code);
            return KeyRoute::Game;
        }
        if !pressed {
            self.waiting.remove(&code);
            return KeyRoute::Dropped;
        }
        match menu_key(&self.map, self.menu, code) {
            Some(k) if !repeat => {
                self.held.insert(code, Some(k));
                if self.moves(code) {
                    self.walking.insert(code);
                }
                KeyRoute::Menu(k)
            }
            // A repeat of a menu key pressed before the menu opened, or a
            // key the menu does not use: the game's once the menu closes.
            _ => {
                self.waiting.insert(code);
                KeyRoute::Dropped
            }
        }
    }

    /// With the menus closed, the keys the game gets back: down while a
    /// menu was open, not used by it or a movement's, and not released
    /// since. The game
    /// takes them as held (repeats: no one-off actions fire).
    pub fn resume(&mut self, menu_open: bool) -> Vec<KeyCode> {
        if menu_open {
            return Vec::new();
        }
        let mut keys: Vec<KeyCode> = self.waiting.drain().collect();
        for code in self.walking.drain() {
            self.held.remove(&code);
            keys.push(code);
        }
        keys.sort_by_key(|k| format!("{k:?}"));
        keys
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
    fn smoke_runs_press_menu_keys_by_name() {
        assert_eq!(parse_ui_key_at("120:tab"), Ok((120, UiKey::Tab)));
        assert_eq!(parse_ui_key_at("5:Escape"), Ok((5, UiKey::Escape)));
        assert_eq!(parse_ui_key_at("7:r"), Ok((7, UiKey::Letter('r'))));
        assert!(parse_ui_key_at("7").is_err());
        assert!(parse_ui_key_at("x:tab").is_err());
        assert!(parse_ui_key_at("7:f12").is_err());
    }

    #[test]
    fn smoke_run_keys_are_released_two_frames_later_without_overflowing() {
        let s = ui_key_schedule(&[(9, UiKey::Tab), (3, UiKey::Enter), (u64::MAX, UiKey::Up)]);
        assert_eq!(
            s,
            vec![
                (3, UiKey::Enter, true),
                (5, UiKey::Enter, false),
                (9, UiKey::Tab, true),
                (11, UiKey::Tab, false),
                (u64::MAX, UiKey::Up, true),
                (u64::MAX, UiKey::Up, false),
            ]
        );
    }

    /// A key a menu took as typed text (a name's letters, E among them)
    /// is held by it: repeats and the release do not reach the game, and a
    /// key the menu has no use for is not the game's once let go.
    #[test]
    fn a_key_typed_into_a_menu_is_the_menus_until_released() {
        let mut r = KeyRouter::default();
        // W: typed text, then the repeats of the system, then let go.
        r.hold(KeyCode::KeyW);
        assert_eq!(r.route(true, KeyCode::KeyW, true, true), KeyRoute::Dropped);
        assert_eq!(
            r.route(true, KeyCode::KeyW, false, false),
            KeyRoute::Menu(UiKey::Up)
        );
        assert!(r.resume(false).is_empty());
        // The box closed, W held again by the player: the game's.
        assert_eq!(r.route(false, KeyCode::KeyW, true, false), KeyRoute::Game);
        // A key down before the menu opened and typed as text after is
        // not given back to the game when the menu closes.
        assert_eq!(r.route(true, KeyCode::KeyH, true, true), KeyRoute::Dropped);
        r.hold(KeyCode::KeyH);
        assert!(r.resume(false).iter().all(|k| *k != KeyCode::KeyH));
        // E typed: its release reaches the menu as its own key, once.
        r.hold(KeyCode::KeyE);
        assert_eq!(
            r.route(true, KeyCode::KeyE, false, false),
            KeyRoute::Menu(UiKey::Enter)
        );
        assert_eq!(
            r.route(true, KeyCode::KeyE, false, false),
            KeyRoute::Dropped
        );
    }

    #[test]
    fn the_text_fields_editing_keys_are_menu_keys() {
        let map = ControlMap::default();
        let ui_key = |c| menu_key(&map, MenuKeys::Plain, c);
        assert_eq!(ui_key(KeyCode::Backspace), Some(UiKey::Backspace));
        assert_eq!(ui_key(KeyCode::Delete), Some(UiKey::Delete));
        let mut r = KeyRouter::default();
        assert_eq!(
            r.route(true, KeyCode::Backspace, true, false),
            KeyRoute::Menu(UiKey::Backspace)
        );
        // Let go after the menu closed: not the game's. A new press
        // with no menu open is.
        assert_eq!(
            r.route(false, KeyCode::Backspace, false, false),
            KeyRoute::Dropped
        );
        assert_eq!(
            r.route(false, KeyCode::Backspace, true, false),
            KeyRoute::Game
        );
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
        assert_eq!(r.route(false, KeyCode::KeyG, true, false), KeyRoute::Game);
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
        assert_eq!(r.route(true, KeyCode::KeyG, true, false), KeyRoute::Dropped);
        assert_eq!(
            r.route(true, KeyCode::KeyG, false, false),
            KeyRoute::Dropped
        );
        assert_eq!(r.route(false, KeyCode::KeyG, true, false), KeyRoute::Game);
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
    fn a_game_key_pressed_while_a_box_is_open_is_the_games_once_it_closes() {
        let mut r = KeyRouter::default();
        assert_eq!(r.route(true, KeyCode::KeyG, true, false), KeyRoute::Dropped);
        assert_eq!(r.route(true, KeyCode::KeyG, true, true), KeyRoute::Dropped);
        assert!(r.resume(true).is_empty(), "the box is still up");
        // The box closes with W still down: the game gets it back now.
        assert_eq!(r.resume(false), vec![KeyCode::KeyG]);
        assert!(r.resume(false).is_empty());
        assert_eq!(r.route(false, KeyCode::KeyG, true, true), KeyRoute::Game);
        assert_eq!(r.route(false, KeyCode::KeyG, false, false), KeyRoute::Game);
    }

    #[test]
    fn a_game_key_released_before_the_box_closes_is_not_given_back() {
        let mut r = KeyRouter::default();
        r.route(true, KeyCode::KeyG, true, false);
        assert_eq!(
            r.route(true, KeyCode::KeyG, false, false),
            KeyRoute::Dropped
        );
        assert!(r.resume(false).is_empty());
    }

    #[test]
    fn a_movement_key_held_since_before_the_box_is_given_back_too() {
        let mut r = KeyRouter::default();
        assert_eq!(r.route(false, KeyCode::KeyG, true, false), KeyRoute::Game);
        // The box opens (the game lets go of movement); W repeats.
        assert_eq!(r.route(true, KeyCode::KeyG, true, true), KeyRoute::Dropped);
        assert_eq!(r.resume(false), vec![KeyCode::KeyG]);
    }

    #[test]
    fn a_key_the_menu_took_is_not_given_back() {
        let mut r = KeyRouter::default();
        r.route(true, KeyCode::Escape, true, false);
        r.route(true, KeyCode::Escape, true, true);
        assert!(r.resume(false).is_empty());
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

    #[test]
    fn a_movement_key_the_menu_took_walks_on_once_it_closes() {
        for code in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] {
            let mut r = KeyRouter::default();
            assert!(matches!(
                r.route(true, code, true, false),
                KeyRoute::Menu(_)
            ));
            assert_eq!(r.route(true, code, true, true), KeyRoute::Dropped);
            assert!(r.resume(true).is_empty(), "the box is still up");
            assert_eq!(r.resume(false), vec![code]);
            assert_eq!(r.route(false, code, true, true), KeyRoute::Game);
            assert_eq!(r.route(false, code, false, false), KeyRoute::Game);
            // Let go before the box closed: nothing to give back.
            r.route(true, code, true, false);
            r.route(true, code, false, false);
            assert!(r.resume(false).is_empty());
        }
    }

    #[test]
    fn a_lost_focus_forgets_the_keys_held_and_waiting() {
        let mut r = KeyRouter::default();
        r.route(true, KeyCode::AltLeft, true, false);
        r.route(true, KeyCode::KeyW, true, false);
        r.route(true, KeyCode::Enter, true, false);
        let mut up = r.focus_lost();
        up.sort_by_key(|k| format!("{k:?}"));
        // The menu is told its keys went up (Alt is not one of them).
        assert_eq!(up, [UiKey::Enter, UiKey::Up]);
        assert!(r.focus_lost().is_empty());
        assert!(r.resume(false).is_empty());
        // No release came: the next press is not swallowed.
        assert_eq!(r.route(false, KeyCode::Enter, true, false), KeyRoute::Game);
    }
}

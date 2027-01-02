//! What the keys and the mouse buttons do in the game, by the bindings of
//! `controlmap.txt` ([`crate::controls`]).
//!
//! Held events set the movement flags; the others are one-shot actions. A
//! key the system repeats while held ([`KeyEvent::repeat`] in winit) must
//! not repeat a one-shot action: a held R would draw and sheathe every
//! repeat, and a held E would activate again and again.
//!
//! What only the viewer has (flying, the torch light, stepping through
//! weapons and spells, the power attack keys) is on function keys that no
//! default binding uses; a binding of the file wins over them.
//!
//! [`KeyEvent::repeat`]: winit::event::KeyEvent::repeat

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sky_render::MoveInput;
use winit::keyboard::KeyCode;

use crate::controls::{ControlMap, Device, GAMEPLAY, key_of_scan, scan_code};

/// What a press or release asks the viewer to do besides the movement
/// flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    None,
    /// Jump (walking).
    Jump,
    /// F1: switch between walking and flying.
    ToggleFly,
    /// F2.
    ToggleTorch,
    Activate,
    /// Save to the quicksave.
    QuickSave,
    /// Load the quicksave.
    QuickLoad,
    /// An attack button (`left`: the left hand's) goes down or up.
    Button {
        left: bool,
        down: bool,
    },
    /// The attack buttons are let go without swinging.
    LetGo,
    /// F6: a power attack at once.
    PowerAttack,
    /// F7: swing both weapons; F8: the dual power attack.
    DualAttack {
        power: bool,
    },
    /// F3: change to the next weapon carried.
    NextWeapon,
    /// F4: put the next spell known in the right hand.
    NextSpell,
    /// The shout key held (true) or let go.
    Shout(bool),
    /// Start or stop sneaking (walking).
    Sneak,
    /// Open the inventory menu ("Quick Inventory").
    Inventory,
    /// Open the magic menu ("Quick Magic").
    Magic,
    /// Open the favourites menu ("Favorites").
    Favorites,
    /// Open the sleep and wait menu to wait ("Wait").
    Wait,
    /// A hotkey ("Hotkey1" to "Hotkey8"), from 0.
    Hotkey(u8),
    /// Open the skills menu directly ("Quick Stats").
    Skills,
    /// Open the tween menu (Skills, Magic, Items, Map).
    Tween,
    /// Draw the weapons or put them away.
    Ready,
    /// Walk instead of running, or run again ("Toggle Always Run").
    ToggleWalk,
    /// First or third person.
    TogglePov,
    /// Walk on without the key held, or stop.
    AutoMove,
    /// A forward or back key went down: it ends the auto-move.
    Steer,
    /// The pause key: the journal's system page.
    Pause,
    /// Open the journal ("Journal").
    Journal,
    /// Open the world map ("Quick Map").
    Map,
    /// A key the menus take, pressed or let go, as a scripted run presses
    /// them by name (`--ui-key-at`). With no menus up it does nothing.
    Menu {
        key: sky_ui::UiKey,
        down: bool,
    },
}

/// The gameplay events this build acts on. The rest (map) are read and do
/// nothing until their menus exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Forward,
    Back,
    StrafeLeft,
    StrafeRight,
    Attack {
        left: bool,
    },
    Activate,
    ReadyWeapon,
    TweenMenu,
    TogglePov,
    Zoom {
        toward: bool,
    },
    Jump,
    Sprint,
    Shout,
    Sneak,
    Run,
    ToggleRun,
    AutoMove,
    Quicksave,
    Quickload,
    Pause,
    Journal,
    QuickInventory,
    QuickMagic,
    QuickStats,
    QuickMap,
    Favorites,
    Wait,
    /// From 0.
    Hotkey(u8),
    /// Of the viewer's function keys.
    Viewer(KeyAction),
}

impl Event {
    pub fn named(name: &str) -> Option<Event> {
        Some(match name {
            "Forward" => Event::Forward,
            "Back" => Event::Back,
            "Strafe Left" => Event::StrafeLeft,
            "Strafe Right" => Event::StrafeRight,
            "Left Attack/Block" => Event::Attack { left: true },
            "Right Attack/Block" => Event::Attack { left: false },
            "Activate" => Event::Activate,
            "Ready Weapon" => Event::ReadyWeapon,
            "Tween Menu" => Event::TweenMenu,
            "Toggle POV" => Event::TogglePov,
            "Zoom In" => Event::Zoom { toward: true },
            "Zoom Out" => Event::Zoom { toward: false },
            "Jump" => Event::Jump,
            "Sprint" => Event::Sprint,
            "Shout" => Event::Shout,
            "Sneak" => Event::Sneak,
            "Run" => Event::Run,
            "Toggle Always Run" => Event::ToggleRun,
            "Auto-Move" => Event::AutoMove,
            "Quicksave" => Event::Quicksave,
            "Quickload" => Event::Quickload,
            "Pause" => Event::Pause,
            "Journal" => Event::Journal,
            "Quick Inventory" => Event::QuickInventory,
            "Quick Magic" => Event::QuickMagic,
            "Quick Stats" => Event::QuickStats,
            "Quick Map" => Event::QuickMap,
            "Favorites" => Event::Favorites,
            "Wait" => Event::Wait,
            "Hotkey1" => Event::Hotkey(0),
            "Hotkey2" => Event::Hotkey(1),
            "Hotkey3" => Event::Hotkey(2),
            "Hotkey4" => Event::Hotkey(3),
            "Hotkey5" => Event::Hotkey(4),
            "Hotkey6" => Event::Hotkey(5),
            "Hotkey7" => Event::Hotkey(6),
            "Hotkey8" => Event::Hotkey(7),
            _ => return None,
        })
    }

    fn viewer(code: KeyCode) -> Option<Event> {
        Some(Event::Viewer(match code {
            KeyCode::F1 => KeyAction::ToggleFly,
            KeyCode::F2 => KeyAction::ToggleTorch,
            KeyCode::F3 => KeyAction::NextWeapon,
            KeyCode::F4 => KeyAction::NextSpell,
            KeyCode::F6 => KeyAction::PowerAttack,
            KeyCode::F7 => KeyAction::DualAttack { power: false },
            KeyCode::F8 => KeyAction::DualAttack { power: true },
            _ => return None,
        }))
    }
}

/// A key or a mouse button (by the file's mouse code).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Key(KeyCode),
    Mouse(u16),
}

/// A key (by its scan code) or mouse button that is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    Key(u16),
    Mouse(u16),
}

/// The bindings, and what is down in the game.
#[derive(Debug, Default)]
pub struct Binds {
    map: Arc<ControlMap>,
    /// What each key down was pressed as: its release ends that, whatever
    /// else is held by then.
    down: HashMap<Source, Event>,
    /// The keyboard codes down, for the chords.
    codes: HashSet<u16>,
}

impl Binds {
    pub fn new(map: Arc<ControlMap>) -> Binds {
        Binds {
            map,
            ..Binds::default()
        }
    }

    pub fn map(&self) -> &ControlMap {
        &self.map
    }

    /// Whether a key of `event` is down.
    pub fn holds(&self, event: Event) -> bool {
        self.down.values().any(|&e| e == event)
    }

    fn event(&self, source: Source) -> Option<Event> {
        let (device, code) = match source {
            Source::Key(key) => (Device::Keyboard, scan_code(key)),
            Source::Mouse(code) => (Device::Mouse, Some(code)),
        };
        let bound = code.and_then(|c| self.map.event(GAMEPLAY, device, c, &self.codes));
        match (bound, source) {
            (Some(name), _) => Event::named(name),
            (None, Source::Key(key)) => Event::viewer(key),
            (None, Source::Mouse(_)) => None,
        }
    }

    /// The keys and buttons the game holds, in a fixed order.
    pub fn held(&self) -> Vec<Held> {
        let mut held: Vec<Held> = self
            .down
            .keys()
            .filter_map(|&s| match s {
                Source::Key(k) => scan_code(k).map(Held::Key),
                Source::Mouse(b) => Some(Held::Mouse(b)),
            })
            .collect();
        held.sort();
        held
    }

    /// Everything down lets go (a menu takes the input, the window loses
    /// the focus): what that asks of the game.
    pub fn release_all(&mut self) -> Vec<KeyAction> {
        let attack = self
            .down
            .values()
            .any(|e| matches!(e, Event::Attack { .. }));
        let shout = self.holds(Event::Shout);
        self.down.clear();
        self.codes.clear();
        attack
            .then_some(KeyAction::LetGo)
            .into_iter()
            .chain(shout.then_some(KeyAction::Shout(false)))
            .collect()
    }
}

/// Applies a key event to the held-key flags and returns the one-shot
/// action it asks for. `walking` says whether the player walks or flies;
/// `repeat` is the system's key repeat.
pub fn apply_key(
    binds: &mut Binds,
    input: &mut MoveInput,
    code: KeyCode,
    pressed: bool,
    repeat: bool,
    walking: bool,
) -> KeyAction {
    if let Some(c) = scan_code(code) {
        if pressed {
            binds.codes.insert(c);
        } else {
            binds.codes.remove(&c);
        }
    }
    apply(binds, input, Source::Key(code), pressed, repeat, walking)
}

/// Has `held` down as it was, with none of the one-shot actions its press
/// asked for.
pub fn hold(binds: &mut Binds, input: &mut MoveInput, held: Held, walking: bool) {
    let source = match held {
        Held::Key(code) => {
            let Some(key) = key_of_scan(code) else { return };
            binds.codes.insert(code);
            Source::Key(key)
        }
        Held::Mouse(code) => Source::Mouse(code),
    };
    // As the system's repeat of a key that was never let go.
    apply(binds, input, source, true, true, walking);
}

/// The same for a mouse button or a notch of the wheel.
pub fn apply_button(
    binds: &mut Binds,
    input: &mut MoveInput,
    code: u16,
    pressed: bool,
    walking: bool,
) -> KeyAction {
    apply(binds, input, Source::Mouse(code), pressed, false, walking)
}

fn apply(
    binds: &mut Binds,
    input: &mut MoveInput,
    source: Source,
    pressed: bool,
    repeat: bool,
    walking: bool,
) -> KeyAction {
    // A release that was never pressed in the game (it was a menu's) only
    // clears the flags.
    let mut known = true;
    let event = if pressed {
        match binds.down.get(&source) {
            Some(&e) => Some(e),
            None => {
                let e = binds.event(source);
                if let Some(e) = e {
                    binds.down.insert(source, e);
                }
                e
            }
        }
    } else {
        binds.down.remove(&source).or_else(|| {
            known = false;
            binds.event(source)
        })
    };
    let Some(event) = event else {
        return KeyAction::None;
    };
    let once = pressed && !repeat;
    let act = |a: KeyAction| if once { a } else { KeyAction::None };
    let change = |a: KeyAction| {
        if once || (!pressed && known) {
            a
        } else {
            KeyAction::None
        }
    };
    match event {
        Event::Forward => {
            input.forward = pressed;
            act(KeyAction::Steer)
        }
        Event::Back => {
            input.back = pressed;
            act(KeyAction::Steer)
        }
        Event::StrafeLeft => {
            input.left = pressed;
            KeyAction::None
        }
        Event::StrafeRight => {
            input.right = pressed;
            KeyAction::None
        }
        // Flying, the jump and sneak keys rise and sink. A release always
        // clears: it may have been pressed flying and let go walking.
        Event::Jump => {
            if !pressed || !walking {
                input.up = pressed;
            }
            if walking {
                act(KeyAction::Jump)
            } else {
                KeyAction::None
            }
        }
        Event::Sneak => {
            if !pressed || !walking {
                input.down = pressed;
            }
            if walking {
                act(KeyAction::Sneak)
            } else {
                KeyAction::None
            }
        }
        // Flying, running is flying faster; walking, the gait reads it
        // from [`Binds::holds`].
        Event::Sprint | Event::Run => {
            input.fast = binds.holds(Event::Sprint) || (!walking && binds.holds(Event::Run));
            KeyAction::None
        }
        Event::Attack { left } => change(KeyAction::Button {
            left,
            down: pressed,
        }),
        Event::Shout => change(KeyAction::Shout(pressed)),
        Event::Activate => act(KeyAction::Activate),
        Event::ReadyWeapon => act(KeyAction::Ready),
        Event::TweenMenu => act(KeyAction::Tween),
        Event::TogglePov => act(KeyAction::TogglePov),
        Event::ToggleRun => act(KeyAction::ToggleWalk),
        Event::AutoMove => act(KeyAction::AutoMove),
        Event::Quicksave => act(KeyAction::QuickSave),
        Event::Quickload => act(KeyAction::QuickLoad),
        Event::Pause => act(KeyAction::Pause),
        Event::Journal => act(KeyAction::Journal),
        Event::QuickInventory => act(KeyAction::Inventory),
        Event::QuickMagic => act(KeyAction::Magic),
        Event::QuickStats => act(KeyAction::Skills),
        Event::QuickMap => act(KeyAction::Map),
        Event::Favorites => act(KeyAction::Favorites),
        Event::Wait => act(KeyAction::Wait),
        Event::Hotkey(n) => act(KeyAction::Hotkey(n)),
        // The wheel is the host's ([`Session`](crate::session::Session)).
        Event::Zoom { .. } => KeyAction::None,
        Event::Viewer(a) => act(a),
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn what_is_held_again_asks_for_nothing_and_is_listed_until_let_go() {
        let (mut binds, mut input) = (Binds::default(), MoveInput::default());
        let held = [Held::Key(17), Held::Mouse(0)];
        for h in held {
            hold(&mut binds, &mut input, h, true);
        }
        assert!(input.forward);
        assert_eq!(binds.held(), held);
        // No scan code, no key.
        hold(&mut binds, &mut input, Held::Key(u16::MAX), true);
        assert_eq!(binds.held(), held);
        binds.release_all();
        assert!(binds.held().is_empty());
    }
}

//! What the viewer's keys do.
//!
//! Held keys set the movement flags; the others are one-shot actions. A
//! key the system repeats while held ([`KeyEvent::repeat`] in winit) must
//! not repeat a one-shot action: a held N would flip between flying and
//! walking every repeat, and a held E would activate again and again.
//!
//! [`KeyEvent::repeat`]: winit::event::KeyEvent::repeat

use sky_render::MoveInput;
use winit::keyboard::KeyCode;

/// What a key press asks the viewer to do besides the movement flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    None,
    /// Jump (walking).
    Jump,
    /// N: switch between walking and flying.
    ToggleFly,
    ToggleTorch,
    Activate,
    /// F5: save to the quicksave.
    QuickSave,
    /// F9: load the quicksave.
    QuickLoad,
    /// Swing at whoever stands in front (R; T for a power attack). With
    /// a bow in hand R draws it; with a spell or a staff it casts.
    Attack {
        power: bool,
    },
    /// R let go: the drawn bow shoots, the charged spell goes.
    AttackRelease,
    /// Q held (true) or let go: the block, or the left hand's spell
    /// (with a weapon in each hand, a swing of the left).
    Block(bool),
    /// G: swing both weapons; B: the dual power attack.
    DualAttack {
        power: bool,
    },
    /// X: change to the next weapon carried.
    NextWeapon,
    /// P: put the next spell known in the right hand.
    NextSpell,
    /// Z held (true) or let go: the shout key (the game's own).
    Shout(bool),
    /// Left Ctrl, walking: start or stop sneaking.
    Sneak,
    /// I: open the inventory menu.
    Inventory,
    /// K: open the skills menu directly (the game's "Quick Stats").
    Skills,
    /// Tab: open the tween menu (Skills, Magic, Items, Map).
    Tween,
    /// H: draw the weapons or put them away.
    Ready,
    /// Caps Lock: walk instead of running, or run again.
    ToggleWalk,
    /// F: first or third person (the game's own key).
    TogglePov,
    Exit,
    /// A key the menus take, pressed or let go, as a scripted run presses
    /// them by name (`--ui-key-at`). With no menus up it does nothing.
    Menu {
        key: sky_ui::UiKey,
        down: bool,
    },
}

/// Applies a key event to the held-key flags and returns the one-shot
/// action it asks for. `walking` says whether the player walks (Space
/// jumps) or flies (Space rises); `repeat` is the system's key repeat.
///
/// Releasing Space always clears the rise flag: it may have been pressed
/// while flying and released after switching to walking.
pub fn apply_key(
    input: &mut MoveInput,
    code: KeyCode,
    pressed: bool,
    repeat: bool,
    walking: bool,
) -> KeyAction {
    let once = pressed && !repeat;
    match code {
        KeyCode::Space => {
            if walking {
                if !pressed {
                    input.up = false;
                }
                return if once {
                    KeyAction::Jump
                } else {
                    KeyAction::None
                };
            }
            input.up = pressed;
        }
        KeyCode::KeyN => {
            return if once {
                KeyAction::ToggleFly
            } else {
                KeyAction::None
            };
        }
        KeyCode::KeyW => input.forward = pressed,
        KeyCode::KeyS => input.back = pressed,
        KeyCode::KeyA => input.left = pressed,
        KeyCode::KeyD => input.right = pressed,
        // Walking, Ctrl sneaks (flying, it sinks, as C does).
        KeyCode::ControlLeft if walking => {
            input.down = false;
            return if once {
                KeyAction::Sneak
            } else {
                KeyAction::None
            };
        }
        KeyCode::KeyC | KeyCode::ControlLeft => input.down = pressed,
        KeyCode::ShiftLeft | KeyCode::ShiftRight => input.fast = pressed,
        KeyCode::KeyL if once => return KeyAction::ToggleTorch,
        KeyCode::KeyE if once => return KeyAction::Activate,
        KeyCode::F5 if once => return KeyAction::QuickSave,
        KeyCode::F9 if once => return KeyAction::QuickLoad,
        KeyCode::KeyR if once => return KeyAction::Attack { power: false },
        KeyCode::KeyR if !pressed => return KeyAction::AttackRelease,
        KeyCode::KeyQ if once => return KeyAction::Block(true),
        KeyCode::KeyQ if !pressed => return KeyAction::Block(false),
        KeyCode::KeyX if once => return KeyAction::NextWeapon,
        KeyCode::KeyP if once => return KeyAction::NextSpell,
        KeyCode::KeyZ if once => return KeyAction::Shout(true),
        KeyCode::KeyZ if !pressed => return KeyAction::Shout(false),
        KeyCode::KeyT if once => return KeyAction::Attack { power: true },
        KeyCode::KeyG if once => return KeyAction::DualAttack { power: false },
        KeyCode::KeyB if once => return KeyAction::DualAttack { power: true },
        KeyCode::KeyI if once => return KeyAction::Inventory,
        KeyCode::KeyK if once => return KeyAction::Skills,
        KeyCode::Tab if once => return KeyAction::Tween,
        KeyCode::KeyH if once => return KeyAction::Ready,
        KeyCode::CapsLock if once => return KeyAction::ToggleWalk,
        KeyCode::KeyF if once => return KeyAction::TogglePov,
        KeyCode::Escape if pressed => return KeyAction::Exit,
        _ => {}
    }
    KeyAction::None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(i: &mut MoveInput, code: KeyCode, walking: bool) -> KeyAction {
        apply_key(i, code, true, false, walking)
    }

    #[test]
    fn i_opens_the_inventory_once_per_press() {
        let mut i = MoveInput::default();
        assert_eq!(press(&mut i, KeyCode::KeyI, true), KeyAction::Inventory);
        assert_eq!(press(&mut i, KeyCode::KeyK, true), KeyAction::Skills);
        assert_eq!(press(&mut i, KeyCode::Tab, true), KeyAction::Tween);
        assert_eq!(press(&mut i, KeyCode::KeyH, true), KeyAction::Ready);
        assert_eq!(
            press(&mut i, KeyCode::CapsLock, true),
            KeyAction::ToggleWalk
        );
        assert_eq!(press(&mut i, KeyCode::KeyF, true), KeyAction::TogglePov);
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyF, true, true, true),
            KeyAction::None
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyI, true, true, true),
            KeyAction::None
        );
    }

    #[test]
    fn a_repeating_key_does_not_repeat_its_action() {
        let mut i = MoveInput::default();
        assert_eq!(press(&mut i, KeyCode::KeyN, true), KeyAction::ToggleFly);
        for code in [
            KeyCode::KeyN,
            KeyCode::KeyE,
            KeyCode::KeyL,
            KeyCode::Space,
            KeyCode::F5,
            KeyCode::F9,
        ] {
            assert_eq!(
                apply_key(&mut i, code, true, true, true),
                KeyAction::None,
                "{code:?}"
            );
        }
        assert_eq!(press(&mut i, KeyCode::KeyE, true), KeyAction::Activate);
        assert_eq!(press(&mut i, KeyCode::KeyL, true), KeyAction::ToggleTorch);
        assert_eq!(press(&mut i, KeyCode::Space, true), KeyAction::Jump);
        assert_eq!(press(&mut i, KeyCode::F5, true), KeyAction::QuickSave);
        assert_eq!(press(&mut i, KeyCode::F9, true), KeyAction::QuickLoad);
        // Ctrl sneaks on foot and sinks in flight.
        assert_eq!(press(&mut i, KeyCode::ControlLeft, true), KeyAction::Sneak);
        assert!(!i.down);
        assert_eq!(press(&mut i, KeyCode::ControlLeft, false), KeyAction::None);
        assert!(i.down);
        apply_key(&mut i, KeyCode::ControlLeft, false, false, false);
        assert!(!i.down);
        assert_eq!(
            press(&mut i, KeyCode::KeyR, true),
            KeyAction::Attack { power: false }
        );
        assert_eq!(
            press(&mut i, KeyCode::KeyT, true),
            KeyAction::Attack { power: true }
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyR, true, true, true),
            KeyAction::None
        );
        // Releasing acts only for what is held: the bow and the block.
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyN, false, false, true),
            KeyAction::None
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyT, false, false, true),
            KeyAction::None
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyR, false, false, true),
            KeyAction::AttackRelease
        );
        assert_eq!(press(&mut i, KeyCode::KeyQ, true), KeyAction::Block(true));
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyQ, true, true, true),
            KeyAction::None
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyQ, false, false, true),
            KeyAction::Block(false)
        );
        assert_eq!(press(&mut i, KeyCode::KeyX, true), KeyAction::NextWeapon);
        assert_eq!(press(&mut i, KeyCode::KeyP, true), KeyAction::NextSpell);
        assert_eq!(press(&mut i, KeyCode::KeyZ, true), KeyAction::Shout(true));
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyZ, true, true, true),
            KeyAction::None,
            "a held shout key does not start again"
        );
        assert_eq!(
            apply_key(&mut i, KeyCode::KeyZ, false, false, true),
            KeyAction::Shout(false)
        );
    }

    #[test]
    fn space_released_after_switching_to_walking_stops_the_rise() {
        let mut i = MoveInput::default();
        // Pressed while flying: rises.
        assert_eq!(press(&mut i, KeyCode::Space, false), KeyAction::None);
        assert!(i.up);
        // F switches to walking with Space still held; releasing Space in
        // walk mode must clear the flag, or flying again would start with
        // the camera rising on its own.
        assert_eq!(
            apply_key(&mut i, KeyCode::Space, false, false, true),
            KeyAction::None
        );
        assert!(!i.up);
    }

    #[test]
    fn walking_space_does_not_rise() {
        let mut i = MoveInput::default();
        press(&mut i, KeyCode::Space, true);
        assert!(!i.up);
    }

    #[test]
    fn movement_keys_follow_press_and_release() {
        let mut i = MoveInput::default();
        press(&mut i, KeyCode::KeyW, true);
        press(&mut i, KeyCode::ShiftLeft, true);
        assert!(i.forward && i.fast);
        apply_key(&mut i, KeyCode::KeyW, false, false, true);
        assert!(!i.forward && i.fast);
        assert_eq!(press(&mut i, KeyCode::Escape, true), KeyAction::Exit);
    }
}

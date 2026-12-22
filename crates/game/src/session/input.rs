//! What the player did this frame ([`Input`]) and what the session does
//! with it: keys routed to the menus or the game, the held movement keys,
//! the one-shot actions, the mouse, and the player's movement.

use sky_ui::{BookClick, UiLayer, UiMouse};
use winit::keyboard::KeyCode;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::keys::{KeyAction, apply_key};
use crate::physics::{Mode, move_input};
use crate::player::Act;
use crate::saves;
use crate::ui::KeyRoute;
use glam::Vec3;
use std::time::Instant;

/// How much of its walking pace the player keeps while sneaking.
const SNEAK_SPEED: f32 = 0.8;

/// A key pressed or let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub code: KeyCode,
    pub pressed: bool,
    /// The system's key repeat.
    pub repeat: bool,
    /// The character the key types, as the layout gives it (None for a
    /// key that types none, or let go).
    pub text: Option<char>,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Other,
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pointer {
    /// The cursor moved to window pixels.
    Cursor { x: f64, y: f64 },
    Button {
        button: PointerButton,
        pressed: bool,
    },
    /// The mouse moved (raw, for looking around).
    Motion { dx: f32, dy: f32 },
    /// The wheel turned by this many notches (positive: away from the
    /// user, toward the player).
    Wheel { notches: f32 },
}

/// What the player did since the last frame, in the order a frame takes
/// it: the mouse, the keys, the actions already mapped from keys (a
/// scripted run's), and the fight's acts.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub pointer: Vec<Pointer>,
    pub keys: Vec<Key>,
    pub actions: Vec<KeyAction>,
    pub acts: Vec<Act>,
}

impl Input {
    /// A key pressed.
    pub fn press(code: KeyCode) -> Input {
        Input {
            keys: vec![Key {
                code,
                pressed: true,
                repeat: false,
                text: None,
            }],
            ..Input::default()
        }
    }

    /// A key let go.
    pub fn release(code: KeyCode) -> Input {
        Input {
            keys: vec![Key {
                code,
                pressed: false,
                repeat: false,
                text: None,
            }],
            ..Input::default()
        }
    }

    /// One action, as if its key was pressed.
    pub fn action(action: KeyAction) -> Input {
        Input {
            actions: vec![action],
            ..Input::default()
        }
    }

    /// One act of the fight.
    pub fn act(act: Act) -> Input {
        Input {
            acts: vec![act],
            ..Input::default()
        }
    }

    /// What the player and a scripted run did, one after the other: the
    /// window's input first, then `other`'s.
    pub fn merge(&mut self, other: Input) {
        self.pointer.extend(other.pointer);
        self.keys.extend(other.keys);
        self.actions.extend(other.actions);
        self.acts.extend(other.acts);
    }

    /// Nothing was done.
    pub fn is_empty(&self) -> bool {
        self.pointer.is_empty()
            && self.keys.is_empty()
            && self.actions.is_empty()
            && self.acts.is_empty()
    }
}

impl<A: AudioOut> Session<A> {
    /// Takes the frame's input: what the keys, the mouse and the acts ask
    /// of the systems below, which run later in the frame.
    pub(super) fn apply_input(&mut self, input: &Input) {
        for p in &input.pointer {
            self.pointer(*p);
        }
        for k in &input.keys {
            self.key(*k);
        }
        for a in &input.actions {
            self.action(*a);
        }
        self.acts.extend(input.acts.iter().copied());
    }

    fn pointer(&mut self, p: Pointer) {
        match p {
            Pointer::Cursor { x, y } => {
                self.cursor = (x, y);
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    ui.mouse(UiMouse::Move { x, y });
                }
            }
            Pointer::Button { button, pressed } => {
                let (x, y) = self.cursor;
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    // A menu takes the mouse: no looking around.
                    self.looking = false;
                    // The book's pages turn with the mouse buttons.
                    let click = match button {
                        PointerButton::Left => Some(BookClick::Left),
                        PointerButton::Right => Some(BookClick::Right),
                        PointerButton::Other => None,
                    };
                    let turned = pressed && click.is_some_and(|c| ui.book_click(c));
                    if !turned && button == PointerButton::Left {
                        ui.mouse(if pressed {
                            UiMouse::Down { x, y }
                        } else {
                            UiMouse::Up { x, y }
                        });
                    }
                } else if matches!(button, PointerButton::Left | PointerButton::Right) {
                    // A press that closed the last menu: its movie still
                    // waits for the release.
                    if !pressed
                        && button == PointerButton::Left
                        && let Some(ui) = self.ui.as_mut()
                    {
                        ui.mouse(UiMouse::Up { x, y });
                    }
                    self.looking = pressed;
                }
            }
            Pointer::Wheel { notches } => {
                // A menu keeps the wheel.
                if !self.ui.as_ref().is_some_and(UiLayer::wants_input) {
                    let was = self.view.third_person;
                    self.view.wheel(notches, self.camera_settings.zoom_step);
                    if was != self.view.third_person {
                        self.log_view();
                    }
                }
            }
            Pointer::Motion { dx, dy } => {
                // The lockpicking menu turns the pick with the mouse.
                if let Some(menu) = self
                    .ui
                    .as_mut()
                    .filter(|u| u.lockpicking_open())
                    .and_then(|u| u.lockpicking())
                {
                    menu.mouse_moved(dx);
                } else if self.looking {
                    self.camera.rotate(dx, dy, 0.003);
                }
            }
        }
    }

    /// A key: to the menu that has the input, or the game's held keys and
    /// one-shot actions.
    fn key(&mut self, k: Key) {
        // A menu with a text field in focus (naming an enchanted item)
        // takes what the keys type, repeats included, before any key's
        // meaning in the menu (E is a letter there, not Enter).
        if k.pressed
            && let Some(c) = k.text.filter(|c| !c.is_control())
            && let Some(ui) = self.ui.as_mut()
            && ui.wants_text()
        {
            self.keys.hold(k.code);
            ui.text_input(c);
            return;
        }
        let menu_open = self.ui.as_ref().is_some_and(UiLayer::wants_input);
        match self.keys.route(menu_open, k.code, k.pressed, k.repeat) {
            crate::ui::KeyRoute::Game => {}
            KeyRoute::Menu(m) => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.key(m, k.pressed);
                }
                return;
            }
            KeyRoute::Dropped => return,
        }
        let walking = self.rig.mode() == Mode::Walk;
        let action = apply_key(&mut self.input, k.code, k.pressed, k.repeat, walking);
        self.action(action);
    }

    /// What a key's one-shot action asks for.
    fn action(&mut self, action: KeyAction) {
        match action {
            KeyAction::None => {}
            KeyAction::Jump => self.jump = true,
            KeyAction::ToggleFly => self.toggle_fly(),
            KeyAction::ToggleTorch => self.torch = !self.torch,
            KeyAction::Activate => self.activate = Some(Instant::now()),
            KeyAction::QuickSave => {
                let path = saves::quicksave_path(&self.saves.dir);
                self.save(path, "quicksave");
            }
            KeyAction::QuickLoad => self.quickload(),
            KeyAction::Attack { power } => {
                self.acts.push(if power { Act::Power } else { Act::Attack });
            }
            KeyAction::AttackRelease => self.acts.push(Act::Loose),
            KeyAction::Block(on) => self.acts.push(if on { Act::Block } else { Act::Unblock }),
            KeyAction::DualAttack { power } => {
                self.acts
                    .push(if power { Act::DualPower } else { Act::Dual });
            }
            KeyAction::NextWeapon => self.acts.push(Act::Weapon),
            KeyAction::NextSpell => self.acts.push(Act::Spell),
            KeyAction::Shout(on) => self
                .acts
                .push(if on { Act::Shout } else { Act::ShoutRelease }),
            KeyAction::Sneak => self.acts.push(Act::Sneak),
            KeyAction::Inventory => self.inventory_request = true,
            KeyAction::Skills => self.skills_request = true,
            KeyAction::Tween => self.tween_request = true,
            KeyAction::Ready => self.acts.push(Act::Ready),
            KeyAction::ToggleWalk => self.acts.push(Act::Walk),
            KeyAction::TogglePov => self.acts.push(Act::View),
            KeyAction::Exit => self.quit = true,
            KeyAction::Menu { key, down } => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.key(key, down);
                }
            }
        }
    }

    /// Moves the camera: the walking player through the collision world,
    /// or the free camera while flying (the world still steps).
    pub(super) fn move_player(&mut self, dt: f32) {
        if self.rig.mode() == Mode::Fly {
            self.camera.update(&self.input, dt);
            self.rig.frame(&sky_physics::MoveInput::default(), dt, true);
            return;
        }
        let feet = self.rig.player().feet();
        let waiting = self.travel.is_waiting();
        let ready = !waiting
            && self
                .travel
                .exterior()
                .is_none_or(|e| e.ready_around(feet, 0));
        let jump = std::mem::take(&mut self.jump);
        let mut input = move_input(&self.input, self.camera.yaw, jump);
        if self.walk_toggle && !self.input.fast {
            input.gait = sky_physics::Gait::Walk;
        }
        // On furniture the jump key only gets up.
        if jump
            && self.rig.player().grounded()
            && !self.furniture.busy()
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver.player_act(crate::player_graph::PlayerAct::Jump);
        }
        if self.sneaking {
            // TODO(unverified): the sneaking movement type's own speeds.
            input.wish *= SNEAK_SPEED;
            input.gait = sky_physics::Gait::Walk;
        }
        if self.items.over_encumbered() {
            // Carrying too much: no running (UESP "Skyrim:Carry Weight").
            input.gait = sky_physics::Gait::Walk;
        }
        if self.turn.is_dead() {
            // A body does not walk.
            input = sky_physics::MoveInput::default();
        }
        self.furniture_step(feet, &mut input, jump);
        // A killmove's victim stands where the pair puts it, facing its
        // killer, and does not move.
        let held = self.ai.as_ref().and_then(|a| a.player_held());
        if let Some((feet, yaw)) = held {
            input = sky_physics::MoveInput::default();
            if self.rig.player().feet().distance(feet) > 1.0 {
                self.rig.hold_at(feet);
            }
            self.camera.yaw = yaw;
        }
        let at = self.rig.frame(&input, dt, ready);
        self.camera.position = at + Vec3::Z * EYE_HEIGHT;
    }

    /// Switches between walking and flying.
    fn toggle_fly(&mut self) {
        let rig = &mut self.rig;
        let feet = self.camera.position - Vec3::Z * EYE_HEIGHT;
        let mode = match rig.mode() {
            Mode::Walk => Mode::Fly,
            Mode::Fly => Mode::Walk,
        };
        rig.set_mode(mode, feet);
        eprintln!("player: {mode:?}");
    }
}

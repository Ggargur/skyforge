//! What the player did this frame ([`Input`]) and what the session does
//! with it: keys routed to the menus or the game, the held movement keys,
//! the one-shot actions, the mouse, and the player's movement.

use sky_ui::{BookClick, ItemMenuKind, JournalPage, UiLayer, UiMouse};
use winit::keyboard::KeyCode;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::controls::{
    Device, GAMEPLAY, ITEM_MENU, MOUSE_LEFT, MOUSE_MIDDLE, MOUSE_RIGHT, WHEEL_DOWN, WHEEL_UP,
    scan_code,
};
use crate::keys::{Event, KeyAction, apply_button, apply_key};
use crate::physics::{Mode, move_input};
use crate::player::Act;
use crate::saves;
use crate::ui::{KeyRoute, MenuKeys};
use glam::Vec3;
use sky_render::MoveInput;
use std::time::Instant;

/// How long after asking a second press of the pause key quits, seconds.
const QUIT_AGAIN: f64 = 3.0;

/// The speed (units a second) below which a sprint gets nowhere.
/// TODO(unverified): ours.
const SPRINT_GOES: f32 = 20.0;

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
    Middle,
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
    /// The window lost the focus.
    FocusLost,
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

    /// The window lost the focus. What was pressed or moved before and
    /// not yet taken by a frame (all of it while the game loads) is
    /// dropped: a frame takes the mouse before the keys, and no release
    /// may follow (Wayland sends none).
    pub fn focus_lost(&mut self) {
        self.keys.retain(|k| !k.pressed);
        self.pointer.retain(|p| {
            matches!(
                p,
                Pointer::Cursor { .. } | Pointer::Button { pressed: false, .. }
            )
        });
        self.pointer.push(Pointer::FocusLost);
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
        // The runtime may be another since `tgm` (a load).
        let god = self.play.god;
        if let Some(rt) = self.runtime_mut() {
            rt.set_god(god);
        }
        self.report_key(input);
        // Under the loading screen nothing is done; what is let go is.
        if self.loading.up {
            // The console opens over the loading screen too.
            for k in &input.keys {
                if !self.console_key(*k) && !k.pressed {
                    self.key(*k);
                }
            }
            if input.pointer.contains(&Pointer::FocusLost) {
                self.pointer(Pointer::FocusLost);
            }
            return;
        }
        for p in &input.pointer {
            self.pointer(*p);
        }
        for k in &input.keys {
            self.key(*k);
        }
        for a in &input.actions {
            self.action(*a);
        }
        self.play.acts.extend(input.acts.iter().copied());
    }

    fn pointer(&mut self, p: Pointer) {
        // Under the console only what is let go does anything.
        if self.console_is_open() {
            match p {
                Pointer::Cursor { x, y } => {
                    self.cursor = (x, y);
                    return;
                }
                Pointer::Button { pressed: true, .. }
                | Pointer::Wheel { .. }
                | Pointer::Motion { .. } => return,
                Pointer::Button { .. } | Pointer::FocusLost => {}
            }
        }
        match p {
            Pointer::Cursor { x, y } => {
                // The right button drags the figure of character creation.
                // (The window gives no raw motion while a menu is up.)
                if self.map.turning && self.creating_character() {
                    self.turn_figure(x - self.cursor.0);
                }
                if self.map.turning {
                    self.turn_map(x, y);
                }
                self.cursor = (x, y);
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    ui.mouse(UiMouse::Move { x, y });
                }
            }
            Pointer::Button { button, pressed } => {
                let (x, y) = self.cursor;
                if button == PointerButton::Right {
                    self.map.turning = pressed;
                    self.map.turned_from = None;
                }
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    // The book's pages turn with the mouse buttons.
                    let click = match button {
                        PointerButton::Left => Some(BookClick::Left),
                        PointerButton::Right => Some(BookClick::Right),
                        PointerButton::Middle | PointerButton::Other => None,
                    };
                    let turned = pressed && click.is_some_and(|c| ui.book_click(c));
                    // The right button is the left hand of the item menus
                    // that equip.
                    // Not under a book read over one, or the console.
                    let hands = ui
                        .open_item_menu()
                        .filter(|k| !matches!(k, ItemMenuKind::Barter))
                        .filter(|_| !ui.book_open() && !ui.console_open());
                    if pressed
                        && button == PointerButton::Right
                        && !ui.message_open()
                        && self.binds.map().binds(
                            ITEM_MENU,
                            Device::Mouse,
                            MOUSE_RIGHT,
                            "LeftEquip",
                        )
                        && let Some(m) = hands.and_then(|k| ui.item_menu(k))
                    {
                        m.equip_left();
                    }
                    if !turned && button == PointerButton::Left {
                        ui.mouse(if pressed {
                            UiMouse::Down { x, y }
                        } else {
                            UiMouse::Up { x, y }
                        });
                    }
                } else {
                    // A press that closed the last menu: its movie still
                    // waits for the release.
                    if !pressed
                        && button == PointerButton::Left
                        && let Some(ui) = self.ui.as_mut()
                    {
                        ui.mouse(UiMouse::Up { x, y });
                    }
                    let code = match button {
                        PointerButton::Left => MOUSE_LEFT,
                        PointerButton::Right => MOUSE_RIGHT,
                        PointerButton::Middle => MOUSE_MIDDLE,
                        PointerButton::Other => return,
                    };
                    self.button(code, pressed);
                }
            }
            Pointer::Wheel { notches } => {
                // A menu keeps the wheel: its lists and the map take it.
                if let Some(ui) = self.ui.as_mut() {
                    ui.wheel(notches);
                }
                if self.menu_open() || notches == 0.0 {
                    return;
                }
                let code = if notches > 0.0 { WHEEL_UP } else { WHEEL_DOWN };
                let bound =
                    self.binds
                        .map()
                        .event(GAMEPLAY, Device::Mouse, code, &Default::default());
                if matches!(bound.and_then(Event::named), Some(Event::Zoom { .. })) {
                    // Nor while furniture has the view (the view key's rule).
                    if !self.player_controls().cam_switch || self.view_taken() {
                        return;
                    }
                    let was = self.view.third_person;
                    let toward = bound == Some("Zoom In");
                    let notches = if toward { 1.0 } else { -1.0 } * notches.abs();
                    self.view.wheel(notches, self.camera_settings.zoom_step);
                    if was != self.view.third_person {
                        self.log_view();
                    }
                } else {
                    self.button(code, true);
                    self.button(code, false);
                }
            }
            Pointer::Motion { dx, dy } => {
                let menu = self.menu_open();
                if let Some(free) = self.play.free_camera.as_mut()
                    && !menu
                {
                    let (dx, dy, rate) = self.controls.turn(dx, dy);
                    free.camera.rotate(dx, dy, rate);
                } else
                // The lockpicking menu turns the pick with the mouse.
                if let Some(menu) = self
                    .ui
                    .as_mut()
                    .filter(|u| u.lockpicking_open())
                    .and_then(|u| u.lockpicking())
                {
                    menu.mouse_moved(dx);
                } else if !self.menu_open()
                    && self.player_controls().looking
                    // The bench's camera is not the mouse's to turn.
                    && self.bone_view().is_none()
                {
                    self.help.performed("Look");
                    let (dx, dy, rate) = self.controls.turn(dx, dy);
                    self.camera.rotate(dx, dy, rate);
                }
            }
            Pointer::FocusLost => {
                let up = self.keys.focus_lost();
                if let Some(ui) = self.ui.as_mut().filter(|u| u.wants_input()) {
                    for key in up {
                        ui.key(key, false);
                    }
                }
                self.map.turning = false;
                if let Some(map) = self.ui.as_mut().and_then(|u| u.map()) {
                    map.let_go();
                }
                self.let_go();
            }
        }
    }

    /// The right button drags the world map round and up and down, unless a
    /// box or the journal is over it. In window pixels.
    fn turn_map(&mut self, x: f64, y: f64) {
        let Some((from_x, from_y)) = self.map.turned_from.replace((x, y)) else {
            return;
        };
        let under = |u: &&mut UiLayer| !u.message_open() && !u.journal_open();
        if let Some(map) = self.ui.as_mut().filter(under).and_then(|u| u.map()) {
            map.turn((x - from_x) as f32, (y - from_y) as f32);
        }
    }

    /// A menu has the keys and the mouse.
    pub fn menu_open(&self) -> bool {
        self.ui.as_ref().is_some_and(UiLayer::wants_input)
    }

    /// The lockpicking menu is up, with nothing over it: the mouse is the
    /// pick's.
    pub fn picking_a_lock(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(|u| u.lockpicking_open() && !u.message_open())
    }

    /// A mouse button in the game.
    fn button(&mut self, code: u16, pressed: bool) {
        if pressed {
            self.performed(Device::Mouse, code);
        }
        let walking = self.rig.mode() == Mode::Walk;
        let action = apply_button(&mut self.binds, &mut self.input, code, pressed, walking);
        self.action(action);
    }

    /// The gameplay event of a press ends its help message.
    ///
    /// TODO(unverified): that the movement keys are the `Move` of a help
    /// message and the mouse its `Look`.
    fn performed(&mut self, device: Device, code: u16) {
        let map = self.binds.map();
        let Some(event) = map.event(GAMEPLAY, device, code, &Default::default()) else {
            return;
        };
        let moves = matches!(event, "Forward" | "Back" | "Strafe Left" | "Strafe Right");
        self.help.performed(event);
        if moves {
            self.help.performed("Move");
        }
    }

    /// The movement keys and whatever else is held are let go, and the
    /// auto-move ends: the menu has the keys that would stop it, and under
    /// some menus (dialogue, crafting) the world goes on.
    // TODO(unverified): whether the original's auto-move outlasts a menu.
    pub(super) fn let_go(&mut self) {
        self.input = MoveInput::default();
        self.play.auto_move = false;
        for action in self.binds.release_all() {
            self.action(action);
        }
    }

    /// A key: to the menu that has the input, or the game's held keys and
    /// one-shot actions.
    fn key(&mut self, k: Key) {
        if self.console_key(k) {
            return;
        }
        // A key held since before it opened the name field (R, Done) does
        // not type into it.
        if self.name_opener == Some(k.code) {
            if k.pressed && k.repeat {
                return;
            }
            self.name_opener = None;
        }
        // A menu with a text field in focus (naming an enchanted item)
        // takes what the keys type, repeats included, before any key's
        // meaning in the menu (E is a letter there, not Enter).
        if let Some(ui) = self.ui.as_ref() {
            self.keys.set_menu(if ui.lockpicking_open() {
                MenuKeys::Lockpicking
            } else if ui.book_open() && !ui.message_open() {
                MenuKeys::Book
            } else if ui.open_item_menu() == Some(ItemMenuKind::Favorites) && !ui.message_open() {
                MenuKeys::Favorites
            } else if ui.map_open() && !ui.message_open() && !ui.journal_open() {
                MenuKeys::Map
            } else {
                MenuKeys::Plain
            });
        }
        if k.pressed
            && let Some(c) = k.text.filter(|c| !c.is_control())
            && let Some(ui) = self.ui.as_mut()
            && ui.wants_text()
        {
            self.keys.hold(k.code);
            ui.text_input(c);
            return;
        }
        let menu_open = self.menu_open();
        match self.keys.route(menu_open, k.code, k.pressed, k.repeat) {
            crate::ui::KeyRoute::Game => {}
            KeyRoute::Menu(m) => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.key(m, k.pressed);
                    if k.pressed && ui.wants_text() {
                        self.name_opener = Some(k.code);
                    }
                }
                return;
            }
            KeyRoute::Dropped => return,
        }
        if k.pressed
            && !k.repeat
            && let Some(code) = scan_code(k.code)
        {
            self.performed(Device::Keyboard, code);
        }
        let walking = self.rig.mode() == Mode::Walk;
        let action = apply_key(
            &mut self.binds,
            &mut self.input,
            k.code,
            k.pressed,
            k.repeat,
            walking,
        );
        self.action(action);
    }

    /// What a key's one-shot action asks for.
    fn action(&mut self, action: KeyAction) {
        if self.stopped(action) {
            return;
        }
        // A follower waiting for an order is let go, no menu opens.
        if matches!(action, KeyAction::Tween | KeyAction::Pause) && self.cancel_favor() {
            return;
        }
        // A beast has no character menus or maps (UESP "Skyrim:Lycanthropy",
        // https://en.uesp.net/wiki/Skyrim:Lycanthropy, and "Skyrim:Vampire
        // Lord"). The vampire lord keeps its favorites, where its powers
        // and "Revert Form" are; the werewolf has none. TODO(unverified):
        // Dawnguard's character key opens the beast's perk tree instead.
        let menu = matches!(
            action,
            KeyAction::Inventory | KeyAction::Skills | KeyAction::Map | KeyAction::Tween
        );
        let magic = matches!(
            action,
            KeyAction::Magic | KeyAction::Favorites | KeyAction::Hotkey(_)
        );
        if (menu || magic)
            && self
                .runtime()
                .is_some_and(|rt| rt.beast_form() && (menu || rt.hands_only()))
        {
            return;
        }
        match action {
            KeyAction::None => {}
            KeyAction::Jump => self.play.jump = true,
            KeyAction::ToggleFly => self.toggle_fly(),
            KeyAction::ToggleTorch => self.torch = !self.torch,
            KeyAction::Activate => self.play.activate = Some(Instant::now()),
            KeyAction::QuickSave => {
                let path = saves::quicksave_path(&self.saves.dir);
                self.save(path, "quicksave");
            }
            KeyAction::QuickLoad => self.quickload(),
            KeyAction::Button { left, down } => self.play.acts.push(Act::Button { left, down }),
            KeyAction::LetGo => self.play.acts.push(Act::LetGo),
            KeyAction::PowerAttack => self.play.acts.push(Act::Power),
            KeyAction::DualAttack { power } => {
                self.play
                    .acts
                    .push(if power { Act::DualPower } else { Act::Dual });
            }
            KeyAction::NextWeapon => self.play.acts.push(Act::Weapon),
            KeyAction::NextSpell => self.play.acts.push(Act::Spell),
            KeyAction::Shout(on) => {
                self.play
                    .acts
                    .push(if on { Act::Shout } else { Act::ShoutRelease })
            }
            KeyAction::Sneak => self.play.acts.push(Act::Sneak),
            KeyAction::Inventory => self.play.inventory_request = true,
            KeyAction::Magic => self.play.magic_request = true,
            KeyAction::Favorites => self.play.favorites_request = true,
            KeyAction::Wait => self.play.wait_request = true,
            KeyAction::Hotkey(n) => self.play.hotkey_requests.push(n),
            KeyAction::Skills => self.play.skills_request = true,
            KeyAction::Map => self.map.request = true,
            KeyAction::Tween => self.play.tween_request = true,
            KeyAction::Ready => self.play.acts.push(Act::Ready),
            KeyAction::ToggleWalk => self.play.acts.push(Act::Walk),
            KeyAction::TogglePov => self.play.acts.push(Act::View),
            KeyAction::AutoMove => self.play.auto_move = !self.play.auto_move,
            KeyAction::Steer => self.play.auto_move = false,
            KeyAction::Journal => {
                self.open_journal(JournalPage::Quests);
            }
            KeyAction::Pause => self.pause(),
            KeyAction::Menu { key, down } => {
                if let Some(ui) = self.ui.as_mut() {
                    ui.key(key, down);
                }
            }
        }
    }

    /// The pause key: the journal's system page, which can quit. Where
    /// there is none (`--no-ui`, a movie that does not load) the key asks,
    /// and pressed again soon it quits.
    fn pause(&mut self) {
        if self.open_journal(JournalPage::System) {
            return;
        }
        // With menus, a door or a load under way only makes the journal
        // wait: pressing again must not quit the game unsaved.
        if self.ui.is_some() && (self.travel.is_waiting() || self.saves.flow.is_loading()) {
            return;
        }
        let now = self.anim_clock;
        if self
            .play
            .pause_asked
            .is_some_and(|at| now - at <= QUIT_AGAIN)
        {
            self.quit = true;
            return;
        }
        self.play.pause_asked = Some(now);
        self.notify("Press Esc again to quit");
    }

    /// Moves the camera: the walking player through the collision world,
    /// or the free camera while flying (the world still steps).
    pub(super) fn move_player(&mut self, dt: f32) {
        // The keys are the free camera's: the player stands.
        let free = self.play.free_camera.is_some();
        if self.rig.mode() == Mode::Fly {
            self.play.sprinting = false;
            if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
                rt.set_sprinting(false);
            }
            if !free {
                self.camera.update(&self.input, dt);
            }
            self.rig.frame(&sky_physics::MoveInput::default(), dt, true);
            self.update_swimming();
            self.leave_water();
            return;
        }
        let feet = self.rig.player().feet();
        let waiting = self.travel.is_waiting();
        let ready = !waiting
            && self
                .travel
                .exterior()
                .is_none_or(|e| e.ready_around(feet, 0));
        let mut jump = std::mem::take(&mut self.play.jump);
        let mut held = self.input;
        held.forward |= self.play.auto_move;
        // A sneaker does not sprint (its graph does not either): the key
        // only rolls it, with the perk Silent Roll (UESP "Skyrim:Sneak"),
        // which is not done. TODO(unverified): that without the perk the
        // key does nothing at all.
        held.fast &= !self.sneaking;
        let controls = self.player_controls();
        if !controls.movement || controls.ai_driven || free {
            held = MoveInput::default();
            jump = false;
        }
        // Neither its body nor its graph.
        jump &= !self.player_staggered();
        let sprint = self.sprint(&mut held);
        let mut input = move_input(&held, self.camera.yaw, jump);
        // Run is the other gait while held.
        if self.walk_toggle != self.binds.holds(Event::Run) && !held.fast {
            input.gait = sky_physics::Gait::Walk;
        }
        input.pitch = self.camera.pitch;
        // A swimmer does not jump, nor does one the shout carries: its
        // clip would be cut.
        jump &= !self.rig.swimming() && !self.rig.player().dashing();
        // On furniture the jump key only gets up.
        if jump
            && !self.play.noclip
            && self.rig.player().grounded()
            && !self.furniture.busy()
            && let Some(ai) = self.ai.as_mut()
        {
            ai.driver.player_act(crate::player_graph::PlayerAct::Jump);
        }
        // What the body does picks the movement type (sneaking, a drawn
        // bow, a raised guard, a swing).
        let speeds = (self.ai.as_ref())
            .and_then(|ai| ai.driver.player_graph())
            .and_then(crate::player_graph::PlayerGraph::gait_speeds);
        self.rig.set_gait_speeds(speeds);
        // What it wears and its `SpeedMult`.
        let rt = self.scripts.as_ref().and_then(|s| s.host.runtime());
        let mult = (self.ai.as_ref().zip(rt))
            .map_or(1.0, |(ai, rt)| ai.driver.combat.move_mult(rt, rt.player()));
        self.rig.set_speed_scale(mult);
        // With no graph to say so, a sneaker only walks.
        if self.sneaking && speeds.is_none() {
            input.gait = sky_physics::Gait::Walk;
        }
        if self.over_encumbered() {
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
        self.hold_killer(&mut input);
        // Through the walls: no jump to make.
        self.rig.set_noclip(self.play.noclip);
        input.jump &= !self.play.noclip;
        self.rig
            .set_can_swim(!self.turn.is_dead() && !self.furniture.busy());
        let at = self.rig.frame(&input, dt, ready);
        let eye = at + Vec3::Z * EYE_HEIGHT;
        let went = (eye - self.camera.position).truncate().length();
        self.camera.position = eye;
        let goes = went > SPRINT_GOES * dt;
        // `IsSprinting` is of a sprint that gets somewhere.
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.set_sprinting(sprint.is_some() && goes);
        }
        if let Some(weight) = sprint.filter(|_| goes) {
            self.pay_sprint(weight, dt);
        }
        self.update_swimming();
        self.update_water(dt, ready);
        self.update_fall();
    }

    /// Whether the sprint key in `held` makes a sprint this frame, and
    /// the worn weight it costs by ([`Session::pay_sprint`]); the key is
    /// taken off it when not. Forward only, with a point of stamina to
    /// start on (UESP "Skyrim:Transport", "Skyrim:Stamina").
    /// TODO(unverified): that one run out of stamina needs the key pressed
    /// anew.
    fn sprint(&mut self, held: &mut sky_render::MoveInput) -> Option<f32> {
        let was = std::mem::take(&mut self.play.sprinting);
        self.play.winded &= held.fast;
        let can = held.fast
            && held.forward
            && !held.back
            && !self.sneaking
            && !self.rig.swimming()
            && !self.rig.player().dashing()
            && !self.furniture.busy()
            && !self.over_encumbered()
            && !self.turn.is_dead()
            && !self.player_staggered()
            && !self.play.winded;
        let rt = (self.scripts.as_mut()).and_then(|s| s.host.runtime_mut())?;
        let me = rt.player();
        // It goes on to the last drop; a start takes a whole point.
        let stamina = rt.actor_value(me, "stamina").unwrap_or(0.0);
        let guard = (self.ai.as_ref()).is_some_and(|ai| ai.driver.combat.guard_bars_sprint(rt));
        // In god mode nothing is spent, so nothing is needed.
        if can && !guard && (rt.god() || stamina >= 1.0 || was && stamina > 0.0) {
            let weight = self
                .ai
                .as_ref()
                .map_or(0.0, |ai| ai.driver.combat.worn_weight(rt, me));
            self.play.sprinting = true;
            Some(weight)
        } else {
            held.fast = false;
            None
        }
    }

    /// `dt` seconds of a sprint that got the player somewhere: one held
    /// against a wall or a door costs nothing (TODO(unverified): what the
    /// original takes there).
    fn pay_sprint(&mut self, weight: f32, dt: f32) {
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        let me = rt.player();
        rt.sprint(me, weight, dt);
        self.play.winded = !rt.god() && rt.actor_value(me, "stamina").unwrap_or(0.0) <= 0.0;
    }

    /// The player's landing costs what its fall does
    /// ([`sky_runtime::fall`]).
    fn update_fall(&mut self) {
        // On the way elsewhere (a load into another space fades out first)
        // what is left behind costs nothing.
        let fell = self.rig.take_fall();
        let Some(height) = fell.filter(|_| !self.travel.is_waiting()) else {
            return;
        };
        let settings = self.ai.as_ref().map_or_else(Default::default, |ai| {
            ai.driver.combat.config.difficulty_settings
        });
        let scale = settings.on_player_fall(self.difficulty);
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            let me = rt.player();
            if rt.fall(me, height, scale).is_some() {
                eprintln!("fall: the player landed from {height:.0} units");
            }
        }
    }

    /// Tells the rest of the game whether the player swims: a swimmer's
    /// hands are free and it does not sneak.
    fn update_swimming(&mut self) {
        let swimming = self.rig.swimming();
        self.turn.set_swimming(swimming);
        if let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) {
            rt.set_player_swimming(swimming);
        }
        if swimming && self.sneaking {
            self.sneaking = false;
            if let Some(ai) = self.ai.as_mut() {
                ai.driver.combat.player.sneaking = false;
            }
        }
    }

    /// Whether the player carries too much to run or travel (not in god
    /// mode).
    pub(super) fn over_encumbered(&self) -> bool {
        self.items.over_encumbered() && !self.play.god
    }

    /// Switches between walking and flying.
    pub(super) fn toggle_fly(&mut self) {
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

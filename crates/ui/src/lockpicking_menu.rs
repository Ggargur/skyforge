//! The lockpicking menu (`interface/lockpickingmenu.swf`): the bottom
//! bar with the lock's level, the lockpicks left, the Lockpicking skill
//! and its meter, and the controls. The lock itself is not in the movie:
//! the game draws the lock, the pick and the tension wrench as models
//! (`sky_game::lockpicking`).
//!
//! The movie's root clip is `LockpickingMenu_mc`, a `LockpickingMenu`.
//! Its names are the movie's own (no mod replaces this menu):
//! `InitExtensions()` registers the `GameDelegate`
//! callbacks the game calls,
//!
//! - `SetLockInfo(skill, nextSkill, percent, lockLevel, picksLeft)`: the
//!   skill now and next, the meter's percent towards it, the lock's
//!   level text (after `$Lock Level: `) and the lockpicks left (`99+`
//!   past 98); it shows the bar;
//! - `UpdatePickAngle(angle)`, `UpdateLockAngle(angle)`,
//!   `UpdatePickHealth(health)`, `UpdateSweetSpot(center, width,
//!   partial)`, `SetPickMinMax(min, max)` and `ToggleDebugMode()`: the
//!   movie's debug display (hidden unless toggled);
//! - `UpdateLockPickingButtonPrompt(lock, pick)`: the gamepad art.
//!
//! The controls the movie shows on a computer: the mouse turns the pick,
//! A and D turn the lock, Tab leaves. The game reads them; the movie
//! takes no keys.
//!
//! # Sources
//!
//! `interface/lockpickingmenu.swf` of the game's data: the names as the
//! file and the running movie give them; whether its code was read when
//! the module was written is not recorded. Its compiled ActionScript
//! was read and compared with this module (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use crate::menu::{Menu, UiKey, Value};

const ROOT: &str = "_root.LockpickingMenu_mc";

/// What the bottom bar shows.
#[derive(Debug, Clone, PartialEq)]
pub struct LockInfo {
    /// The Lockpicking skill now.
    pub skill: u32,
    /// Its share of the way to the next level, 0..=100.
    pub percent: f32,
    /// The lock's level ("Adept").
    pub level: String,
    pub picks_left: u32,
}

/// What the player did in the lockpicking menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockpickingEvent {
    /// Leave (Tab or Escape).
    Exit,
}

/// The lockpicking menu.
pub struct LockpickingMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    events: Vec<LockpickingEvent>,
    drawn: Option<std::time::Instant>,
    /// A and D held (turning the lock).
    turn: [bool; 2],
    /// The arrow keys held (turning the pick without a mouse).
    arrows: [bool; 2],
    /// Mouse movement since the last take, in pixels.
    mouse: f32,
    /// The bar's figures last shown.
    info: Option<LockInfo>,
}

fn num(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

impl LockpickingMenu {
    pub fn new(menu: Menu) -> LockpickingMenu {
        LockpickingMenu {
            menu,
            open: false,
            initialized: false,
            events: Vec::new(),
            drawn: None,
            turn: [false; 2],
            arrows: [false; 2],
            mouse: 0.0,
            info: None,
        }
    }

    /// Runs the menu on another movie (the base game's, when a mod's
    /// misbehaves): an open menu opens again on it. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open
            && let Some(info) = self.info.clone()
        {
            self.open(&info);
        }
        old
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Whether the menu is up (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the menu with `info` in the bar.
    pub fn open(&mut self, info: &LockInfo) {
        if !self.initialized {
            self.menu.invoke(&format!("{ROOT}.InitExtensions"), &[]);
            self.menu
                .invoke(&format!("{ROOT}.SetPlatform"), &[num(0), false.into()]);
            self.menu.delegate("SetPickMinMax", &[num(-90), num(90)]);
            self.initialized = true;
        }
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.open = true;
        self.drawn = None;
        self.turn = [false; 2];
        self.arrows = [false; 2];
        self.mouse = 0.0;
        self.set_info(info);
    }

    /// Shows `info` in the bar.
    pub fn set_info(&mut self, info: &LockInfo) {
        self.info = Some(info.clone());
        let skill = info.skill.min(100);
        let args = [
            num(skill),
            num((skill + 1).min(100)),
            num(info.percent.clamp(0.0, 100.0)),
            Value::String(info.level.clone()),
            num(info.picks_left),
        ];
        self.menu.delegate("SetLockInfo", &args);
    }

    /// The pick, the lock and the pick's health for the debug display.
    pub fn set_state(&mut self, pick: f32, lock: f32, health: f32) {
        if !self.open {
            return;
        }
        self.menu.delegate("UpdatePickAngle", &[num(pick)]);
        self.menu.delegate("UpdateLockAngle", &[num(lock)]);
        self.menu.delegate(
            "UpdatePickHealth",
            &[num((health * 100.0).clamp(0.0, 100.0))],
        );
    }

    /// Takes the menu down without the movie (its scripts were stopped),
    /// telling the game, as Tab does.
    pub fn abandon(&mut self) {
        if self.open {
            self.close();
            self.events.push(LockpickingEvent::Exit);
        }
    }

    /// Closes the menu.
    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.menu.set(&format!("{ROOT}._visible"), false.into());
        }
    }

    /// Runs the movie; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if self.open {
            self.menu.advance(dt);
            self.menu.take_calls();
        }
    }

    /// Draws the menu (nothing when closed), at most at the movie's frame
    /// rate.
    pub fn render(&mut self) {
        if !self.open {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key while the menu is up: Tab and Escape leave, A and D turn
    /// the lock while held, the left and right arrows turn the pick.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        match key {
            UiKey::Tab | UiKey::Escape if down => self.events.push(LockpickingEvent::Exit),
            UiKey::Letter('a') => self.turn[0] = down,
            UiKey::Letter('d') => self.turn[1] = down,
            UiKey::Left => self.arrows[0] = down,
            UiKey::Right => self.arrows[1] = down,
            _ => {}
        }
    }

    /// The mouse moved `dx` pixels across while the menu is up.
    pub fn mouse_moved(&mut self, dx: f32) {
        if self.open && dx.is_finite() {
            self.mouse = (self.mouse + dx).clamp(-10_000.0, 10_000.0);
        }
    }

    /// Whether the player holds the lock turned (A or D).
    pub fn turning(&self) -> bool {
        self.open && (self.turn[0] || self.turn[1])
    }

    /// The arrow keys held: −1 left, 1 right, 0 neither (or both).
    pub fn arrow_turn(&self) -> f32 {
        f32::from(u8::from(self.arrows[1])) - f32::from(u8::from(self.arrows[0]))
    }

    /// Mouse movement across since the last take, in pixels.
    pub fn take_mouse(&mut self) -> f32 {
        std::mem::take(&mut self.mouse)
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<LockpickingEvent> {
        std::mem::take(&mut self.events)
    }
}

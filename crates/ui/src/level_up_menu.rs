//! The level-up menu (`interface/levelupmenu.swf`): "You leveled up!
//! Choose an attribute to advance:" over three buttons.
//!
//! The movie's root clip is `LevelUpMenu_mc`, a `LevelUpMenu` with the
//! CLIK buttons `HealthButton`, `MagickaButton` and `StaminaButton`. Its
//! names are the movie's own: `_root`'s
//! `InitExtensions()` has the clip listen to the buttons, and a press
//! calls the game through `GameDelegate` with `addHealth`, `addMagicka`
//! or `addStamina` (and `PlaySound("UIMenuOK")`). The movie takes no
//! keys of its own: the arrows move the focus between the buttons as they
//! stand on screen (Magicka, Health, Stamina) and Enter presses the
//! focused one, the way the mouse would.
//!
//! # Sources
//!
//! `interface/levelupmenu.swf` of the game's data: the names as the
//! file and the running movie give them; whether its code was read when
//! the module was written is not recorded. Its compiled ActionScript
//! was read and compared with this module (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/levelupmenu.swf";

const ROOT: &str = "_root.LevelUpMenu_mc";
const BUTTONS: [&str; 3] = ["HealthButton", "MagickaButton", "StaminaButton"];
/// The buttons left to right on screen: Magicka, Health, Stamina.
const ON_SCREEN: [usize; 3] = [1, 0, 2];

/// The attribute the player chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelUpChoice {
    Health,
    Magicka,
    Stamina,
}

/// The level-up menu.
pub struct LevelUpMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    focused: usize,
    chosen: Vec<LevelUpChoice>,
    drawn: Option<std::time::Instant>,
}

impl LevelUpMenu {
    pub fn new(menu: Menu) -> LevelUpMenu {
        LevelUpMenu {
            menu,
            open: false,
            initialized: false,
            focused: 0,
            chosen: Vec::new(),
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Runs the menu on another movie (the base game's, when a mod's
    /// misbehaves); an open menu opens again on it. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            self.open();
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Shows the menu, the health button focused.
    pub fn open(&mut self) {
        if !self.initialized {
            self.menu.invoke("_root.InitExtensions", &[]);
            self.initialized = true;
        }
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.open = true;
        self.drawn = None;
        self.focus(0);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.menu.set(&format!("{ROOT}._visible"), false.into());
    }

    /// The choices made since the last take.
    pub fn take_choices(&mut self) -> Vec<LevelUpChoice> {
        std::mem::take(&mut self.chosen)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
    }

    fn handle_calls(&mut self) -> bool {
        let Some(choice) = choice(&self.menu.take_calls()) else {
            return false;
        };
        self.chosen.push(choice);
        self.close();
        true
    }

    /// Draws the menu at most at the movie's frame rate.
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

    /// A key: the arrows move the focus, Enter or E presses the focused
    /// button. Escape does nothing: the choice must be made.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        self.menu.key(key, down);
        if self.handle_calls() || !down {
            return;
        }
        match key {
            UiKey::Enter | UiKey::Space | UiKey::Letter('e') => {
                self.menu.click(&button(self.focused));
                self.handle_calls();
            }
            UiKey::Right | UiKey::Down | UiKey::Tab => self.focus(beside(self.focused, 1)),
            UiKey::Left | UiKey::Up => self.focus(beside(self.focused, 2)),
            _ => {}
        }
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }

    /// The button with the focus (0 health, 1 magicka, 2 stamina).
    pub fn focused(&self) -> usize {
        self.focused
    }

    fn focus(&mut self, index: usize) {
        self.focused = index;
        self.menu
            .invoke("Selection.setFocus", &[Value::String(button(index))]);
    }
}

/// The attribute the first of `calls` chose.
fn choice(calls: &[UiCall]) -> Option<LevelUpChoice> {
    calls.iter().find_map(|c| match c.name.as_str() {
        "addHealth" => Some(LevelUpChoice::Health),
        "addMagicka" => Some(LevelUpChoice::Magicka),
        "addStamina" => Some(LevelUpChoice::Stamina),
        _ => None,
    })
}

/// The button `step` places to the right of `index` on screen (2: one
/// to the left), wrapping around.
fn beside(index: usize, step: usize) -> usize {
    let at = ON_SCREEN.iter().position(|&b| b == index).unwrap_or(0);
    ON_SCREEN[(at + step) % 3]
}

fn button(index: usize) -> String {
    format!("{ROOT}.{}", BUTTONS[index.min(2)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str) -> UiCall {
        UiCall {
            name: name.into(),
            args: vec![Value::Number(0.0)],
        }
    }

    #[test]
    fn the_arrows_follow_the_buttons_on_screen() {
        // Magicka, Health, Stamina from left to right.
        assert_eq!(beside(0, 1), 2);
        assert_eq!(beside(0, 2), 1);
        assert_eq!(beside(2, 1), 1);
        assert_eq!(beside(1, 2), 2);
    }

    #[test]
    fn the_movies_calls_name_the_attribute() {
        assert_eq!(
            choice(&[call("PlaySound"), call("addMagicka")]),
            Some(LevelUpChoice::Magicka)
        );
        assert_eq!(choice(&[call("addStamina")]), Some(LevelUpChoice::Stamina));
        assert_eq!(choice(&[call("PlaySound")]), None);
    }
}

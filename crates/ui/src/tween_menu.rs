//! The tween menu (`interface/tweenmenu.swf`): the character menu Tab
//! opens, with Skills at the top, Magic, Items and the Map around it, and
//! the date and the level meter in a bar below.
//!
//! The movie's root clip `TweenMenu_mc` is a `TweenMenu`;
//! `_root.InitExtensions()` registers its `GameDelegate` callbacks:
//!
//! - `StartOpenMenuAnim(levelUp, date, level, levelPercent)`: plays the
//!   menu in (calling the game's `OpenAnimFinished` at its end) with the
//!   date, the player's level and the level meter. With `levelUp` the top
//!   entry reads "LEVEL UP".
//! - `StartCloseMenuAnim()`: plays it out, then calls `CloseMenu`.
//! - `HideMenu()` and `ShowMenu()`: hides it, or shows it fully open,
//!   with no animation (while a menu it opened is up).
//! - `ResetStatsButton()`: the top entry reads "SKILLS" again.
//!
//! The movie serves one opening (it is kept here so that Tab does not
//! load a file): [`TweenMenu::open`] clears what the last one left.
//!
//! The movie takes the keys itself (the focus is set in
//! `InitExtensions`): the arrows highlight Skills (up), Magic (left),
//! Items (right) or the Map (down) and call `HighlightMenu`, Enter
//! calls `OpenHighlightedMenu` with that entry's index, and Tab calls
//! `StartCloseMenu`. The pointer over one of the four entries highlights
//! it and a press on it opens it: each entry's rectangle asks
//! Scaleform's `Mouse.getTopMostEntity()` whether it is what is under the
//! pointer, so the clicks need the bridge's (`mouse_extensions`; a test
//! on the game's movie clicks all four). Escape is Tab's key here as in
//! the game.
//!
//! # Sources
//!
//! `interface/tweenmenu.swf` of the game's data: its compiled
//! ActionScript, read for the names, for what they do and for what one
//! opening leaves behind, and the running movie. It was compared with
//! this module (docs/clean-room.md, "The interface movies"); nothing of
//! the movie's code is here.

use crate::menu::{Menu, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/tweenmenu.swf";

const ROOT: &str = "_root.TweenMenu_mc";

/// What the tween menu opens, in the movie's numbering of its entries
/// (`OpenHighlightedMenu`'s argument).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TweenSection {
    Skills,
    Magic,
    Items,
    Map,
}

impl TweenSection {
    fn from_index(i: i64) -> Option<TweenSection> {
        Some(match i {
            1 => TweenSection::Skills,
            2 => TweenSection::Magic,
            3 => TweenSection::Items,
            4 => TweenSection::Map,
            _ => return None,
        })
    }
}

/// What the bar shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TweenInfo {
    /// The date, as the game writes it.
    pub date: String,
    pub level: u16,
    /// The way to the next level, 0 to 1.
    pub progress: f32,
    /// A level-up waits: the top entry reads "LEVEL UP".
    pub level_up: bool,
}

/// What the player did in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TweenEvent {
    /// An entry was chosen: the game closes the menu and opens that one
    /// (the tween menu hides, [`TweenMenu::hide`], and shows again when
    /// it closes, [`TweenMenu::show`]).
    Open(TweenSection),
    /// The menu played out and closed.
    Closed,
}

/// The tween menu.
pub struct TweenMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    info: TweenInfo,
    events: Vec<TweenEvent>,
    drawn: Option<std::time::Instant>,
}

impl TweenMenu {
    pub fn new(menu: Menu) -> TweenMenu {
        TweenMenu {
            menu,
            open: false,
            initialized: false,
            info: TweenInfo::default(),
            events: Vec::new(),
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
            let info = self.info.clone();
            self.open(info);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Plays the menu in over `info`.
    pub fn open(&mut self, info: TweenInfo) {
        if !self.initialized {
            self.menu.invoke("_root.InitExtensions", &[]);
            self.initialized = true;
        }
        self.open = true;
        self.drawn = None;
        self.reset_movie();
        self.menu.delegate(
            "StartOpenMenuAnim",
            &[
                Value::Bool(info.level_up),
                Value::String(info.date.clone()),
                Value::String(info.level.to_string()),
                Value::Number(f64::from(percent(info.progress))),
            ],
        );
        self.info = info;
    }

    /// Puts the movie back as it loaded, where the last opening left a
    /// mark: it is written for one opening. Tab sets `bClosing`, after
    /// which it takes no key or click, and nothing in it clears that; the
    /// highlight and the "LEVEL UP" label stay too.
    fn reset_movie(&mut self) {
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.menu.set(&format!("{ROOT}.bClosing"), false.into());
        self.menu.invoke(
            &format!("{ROOT}.Selections_mc.gotoAndStop"),
            &[Value::String("None".into())],
        );
        self.menu.delegate("ResetStatsButton", &[]);
    }

    /// Hides the menu while a menu it opened is up.
    pub fn hide(&mut self) {
        if self.open {
            self.menu.delegate("HideMenu", &[]);
        }
    }

    /// Shows it again, fully open, when that menu closed.
    pub fn show(&mut self) {
        if self.open {
            self.menu.delegate("ShowMenu", &[]);
        }
    }

    /// Closes it at once, with no animation.
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.menu.set(&format!("{ROOT}._visible"), false.into());
        self.events.push(TweenEvent::Closed);
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<TweenEvent> {
        std::mem::take(&mut self.events)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
    }

    fn handle_calls(&mut self) {
        for call in self.menu.take_calls() {
            match call.name.as_str() {
                "OpenHighlightedMenu" => {
                    // The movie's call carries the entry's number last.
                    let index = match call.args.last() {
                        Some(Value::Number(n)) if n.is_finite() => *n as i64,
                        _ => continue,
                    };
                    if let Some(s) = TweenSection::from_index(index) {
                        self.events.push(TweenEvent::Open(s));
                    }
                }
                "CloseMenu" => self.close(),
                _ => {}
            }
        }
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

    /// A key, for the movie (Escape as Tab).
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        let key = if key == UiKey::Escape {
            UiKey::Tab
        } else {
            key
        };
        self.menu.key(key, down);
        self.handle_calls();
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }
}

/// A share as the meter takes it, 0 to 100.
fn percent(share: f32) -> f32 {
    if share.is_finite() {
        (share * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entries_are_numbered_as_the_movie_numbers_them() {
        let all: Vec<_> = (0..6).map(TweenSection::from_index).collect();
        assert_eq!(
            all,
            [
                None,
                Some(TweenSection::Skills),
                Some(TweenSection::Magic),
                Some(TweenSection::Items),
                Some(TweenSection::Map),
                None
            ]
        );
    }
}

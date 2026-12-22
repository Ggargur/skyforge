//! The loading screen (`interface/loadingmenu.swf`): a tip and the level
//! bar over black.
//!
//! Sources: the compiled ActionScript of the game's own `loadingmenu.swf`
//! (docs/clean-room.md, "The interface movies"), read for how the movie
//! behaves and what it expects of the engine; nothing of its code is
//! here. `_root.InitExtensions()` sets it up. Its menu is `_root.Menu_mc`:
//! `FadeInMenu` brings it up, asking the game for `RequestPlayerInfo`
//! (answered with `SetLevelProgress(level, percent, showMeter)`) and
//! `RequestLoadingText` (answered with `SetLoadingText`), and
//! `FadeOutMenu` lets it fade in again next time. The text's own timeline
//! asks for `RequestLoadingText` again after a while.
//!
//! The movie asks with callbacks that hold only during the call, so the
//! answers go to those methods by name. TODO(unverified): the same text is
//! given each time it asks; the original may give another.

use std::time::Duration;

use crate::item_menu::num;
use crate::menu::{Menu, Value};

/// The movie.
pub const PATH: &str = "interface/loadingmenu.swf";

const MENU: &str = "_root.Menu_mc";

pub struct LoadingMenu {
    menu: Menu,
    open: bool,
    text: String,
    /// The player's level and the way to the next, 0 to 1; `None` hides
    /// the meter.
    level: Option<(u16, f32)>,
}

impl LoadingMenu {
    pub fn new(mut menu: Menu) -> LoadingMenu {
        for _ in 0..2 {
            menu.advance(Duration::from_secs_f64(1.0 / menu.frame_rate().max(1.0)));
        }
        menu.invoke("_root.InitExtensions", &[]);
        LoadingMenu {
            menu,
            open: false,
            text: String::new(),
            level: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Brings the screen up, with no tip yet.
    pub fn open(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        self.text.clear();
        self.level = None;
        self.menu.invoke(&format!("{MENU}.FadeInMenu"), &[]);
        self.answer();
    }

    pub fn close(&mut self) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        self.menu.invoke(&format!("{MENU}.FadeOutMenu"), &[]);
        self.answer();
    }

    /// The tip and the level bar, once the game knows them.
    pub fn set(&mut self, text: &str, level: Option<(u16, f32)>) {
        text.clone_into(&mut self.text);
        self.level = level;
        self.send_text();
        self.send_level();
    }

    pub fn update(&mut self, dt: Duration) {
        if self.open {
            self.menu.advance(dt);
            self.answer();
        }
    }

    /// The tip as the movie's field holds it.
    pub fn shown_text(&mut self) -> String {
        let path = format!("{MENU}.LoadingText.text");
        match self.menu.get(&path) {
            Value::String(s) => s,
            _ => String::new(),
        }
    }

    fn send_text(&mut self) {
        let text = Value::String(self.text.clone());
        self.menu
            .invoke(&format!("{MENU}.SetLoadingText"), &[text]);
        self.menu.fit_text(&format!("{MENU}.LoadingText"));
    }

    fn send_level(&mut self) {
        let (level, progress) = self.level.unwrap_or_default();
        let args = [
            num(u32::from(level)),
            Value::Number(f64::from(progress.clamp(0.0, 1.0) * 100.0)),
            self.level.is_some().into(),
        ];
        self.menu
            .invoke(&format!("{MENU}.SetLevelProgress"), &args);
    }

    fn answer(&mut self) {
        for call in self.menu.take_calls() {
            match call.name.as_str() {
                "RequestPlayerInfo" => self.send_level(),
                "RequestLoadingText" => self.send_text(),
                _ => {}
            }
        }
    }
}

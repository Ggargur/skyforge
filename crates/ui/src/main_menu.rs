//! The main menu (`interface/startmenu.swf`): Continue, New, Load, Quit.
//!
//! Sources: the compiled ActionScript of the game's own `startmenu.swf`
//! (docs/clean-room.md, "The interface movies"), read for how the movie
//! behaves and what it expects of the engine; nothing of its code is
//! here. The movie is under `_root.MenuHolder.Menu_mc`;
//! `_root.InitExtensions()` and `_root.SetPlatform(0, false)` start it and
//! the `sendMenuProperties` callback builds the list. Its arguments, in
//! order: whether to offer Quit, whether there is a save (Continue, and
//! Load not greyed), the version line, whether to show "press start", the
//! anniversary banner, downloadable content, help, the mod manager,
//! Creations, that no login is needed, and two more, off.
//!
//! - `NEW`, `CONTINUE`: the entry was chosen. TODO(unverified): the movie
//!   has confirmation panels for both (`ConfirmNewGame`,
//!   `ConfirmContinue`); whether the original uses them is not known, and
//!   neither is shown.
//! - `PopulateCharacterList(list, batch)`: Load was chosen. The original
//!   then lists characters; saves here hold no character, so the saves go
//!   into the list at once, followed by `onSaveLoadBatchComplete`.
//! - `IsOKtoLoad(i)`: `ConfirmOKToLoad`; the movie asks "Load this game?",
//!   fades out and calls `LoadGame(i)`. `FadeInMenu` brings it back.
//! - `DeleteSave(i)`, `PrepSaveGameScreenshot(i)` (`ScreenshotReady`, the
//!   picture as in the journal, [`crate::journal_menu`]), and
//!   `QuitToDesktop` once its own question is answered.
//!
//! Credits is taken off the list (there is no credits screen); the movie's
//! sounds (`PlaySound`) are not played.

use crate::item_menu::num;
use crate::journal_menu::{MAX_SAVE_ROWS, SaveRow, save_entry};
use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/startmenu.swf";

const MAIN_LIST: &str = "_root.MenuHolder.Menu_mc.MainList";
const SAVES: &str = "_root.MenuHolder.Menu_mc.SaveLoadListHolder.List_mc";

/// What the player chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainMenuEvent {
    Continue,
    New,
    /// The save list is asked for: answer with [`MainMenu::set_saves`].
    ListSaves,
    Load(usize),
    Delete(usize),
    /// The row's picture is asked for: answer with
    /// [`MainMenu::show_screenshot`].
    Screenshot(usize),
    Quit,
}

pub struct MainMenu {
    menu: Menu,
    events: Vec<MainMenuEvent>,
    /// What [`MainMenu::show`] was last told.
    saves: Option<bool>,
    rows: usize,
    drawn: Option<std::time::Instant>,
}

impl MainMenu {
    /// The menu on a freshly loaded movie, its list not yet built
    /// ([`MainMenu::show`]).
    pub fn new(mut menu: Menu) -> MainMenu {
        // The movie finishes setting itself up on its first frames.
        for _ in 0..2 {
            menu.advance(std::time::Duration::from_secs_f64(
                1.0 / menu.frame_rate().max(1.0),
            ));
        }
        menu.invoke("_root.InitExtensions", &[]);
        menu.invoke("_root.SetPlatform", &[num(0), false.into()]);
        // Tab is the movie's back key: Flash's own Tab, which moves the
        // focus from clip to clip, would take the keys away from its lists.
        menu.set("_root.tabChildren", false.into());
        MainMenu {
            menu,
            events: Vec::new(),
            saves: None,
            rows: 0,
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Builds the list: with `saves`, Continue and Load are offered.
    pub fn show(&mut self, saves: bool) {
        self.saves = Some(saves);
        let off = Value::Bool(false);
        let args = [
            true.into(),
            saves.into(),
            Value::String(env!("CARGO_PKG_VERSION").to_owned()),
            off.clone(),
            off.clone(),
            off.clone(),
            off.clone(),
            off.clone(),
            off.clone(),
            true.into(),
            off,
        ];
        self.menu.delegate("sendMenuProperties", &args);
        self.drop_entry("$CREDITS");
        self.handle_calls();
    }

    pub(crate) fn shown(&self) -> Option<bool> {
        self.saves
    }

    /// The entries of the main list: their texts and whether greyed.
    pub fn entries(&mut self) -> Vec<(String, bool)> {
        let Value::Number(n) = self.menu.get(&format!("{MAIN_LIST}.EntriesA.length")) else {
            return Vec::new();
        };
        (0..(n as usize).min(16))
            .filter_map(|i| {
                let path = format!("{MAIN_LIST}.EntriesA.{i}");
                let Value::String(text) = self.menu.get(&format!("{path}.text")) else {
                    return None;
                };
                let off = self.menu.get(&format!("{path}.disabled")) == Value::Bool(true);
                Some((text, off))
            })
            .collect()
    }

    fn drop_entry(&mut self, text: &str) {
        if let Some(i) = self.entries().iter().position(|(t, _)| t == text) {
            self.menu.invoke(
                &format!("{MAIN_LIST}.EntriesA.splice"),
                &[num(i as u32), num(1)],
            );
            self.menu
                .invoke(&format!("{MAIN_LIST}.InvalidateData"), &[]);
        }
    }

    /// The answer to [`MainMenuEvent::ListSaves`], newest first.
    pub fn set_saves(&mut self, rows: &[SaveRow]) {
        let rows = &rows[..rows.len().min(MAX_SAVE_ROWS)];
        let entries: Vec<Value> = rows.iter().map(save_entry).collect();
        self.menu.invoke(
            &format!("{SAVES}.EntriesA.splice"),
            &[num(0), num(1_000_000)],
        );
        if !entries.is_empty() {
            self.menu
                .invoke(&format!("{SAVES}.EntriesA.push"), &entries);
        }
        self.rows = rows.len();
        let n = num(rows.len() as u32);
        self.menu
            .delegate("onSaveLoadBatchComplete", &[true.into(), n.clone(), n]);
        self.handle_calls();
    }

    /// The choice did not go through: the menu comes back.
    pub fn fade_in(&mut self) {
        self.menu.delegate("FadeInMenu", &[]);
        self.handle_calls();
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<MainMenuEvent> {
        std::mem::take(&mut self.events)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        self.menu.advance(dt);
        self.handle_calls();
    }

    fn handle_calls(&mut self) {
        for _ in 0..4 {
            let calls = self.menu.take_calls();
            if calls.is_empty() {
                return;
            }
            for c in calls {
                self.handle(&c);
            }
        }
    }

    fn handle(&mut self, c: &UiCall) {
        // `args[0]` is the delegate's response id.
        let row = || match c.args.get(1) {
            Some(Value::Number(n)) if *n >= 0.0 && (*n as usize) < self.rows => Some(*n as usize),
            _ => None,
        };
        match c.name.as_str() {
            "CONTINUE" => self.events.push(MainMenuEvent::Continue),
            "NEW" => self.events.push(MainMenuEvent::New),
            "PopulateCharacterList" => self.events.push(MainMenuEvent::ListSaves),
            "IsOKtoLoad" => {
                self.menu.delegate("ConfirmOKToLoad", &[]);
            }
            "LoadGame" => {
                if let Some(i) = row() {
                    self.events.push(MainMenuEvent::Load(i));
                }
            }
            "DeleteSave" => {
                if let Some(i) = row() {
                    self.rows -= 1;
                    self.events.push(MainMenuEvent::Delete(i));
                }
            }
            "PrepSaveGameScreenshot" => match row() {
                Some(i) => self.events.push(MainMenuEvent::Screenshot(i)),
                None => self.show_screenshot(None),
            },
            "QuitToDesktop" => self.events.push(MainMenuEvent::Quit),
            _ => {}
        }
    }

    /// The answer to [`MainMenuEvent::Screenshot`]: the picture as PNG,
    /// None for a save without one. The movie fills the card then.
    pub fn show_screenshot(&mut self, png: Option<Vec<u8>>) {
        self.menu.set_screenshot(png);
        self.menu.delegate("ScreenshotReady", &[]);
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key: Escape is the movie's Tab (back).
    pub fn key(&mut self, key: UiKey, down: bool) {
        let key = if key == UiKey::Escape {
            UiKey::Tab
        } else {
            key
        };
        self.menu.key(key, down);
        self.handle_calls();
    }

    pub fn mouse(&mut self, m: UiMouse) {
        self.menu.mouse(m);
        self.handle_calls();
    }
}

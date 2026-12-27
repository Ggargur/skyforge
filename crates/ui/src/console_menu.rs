//! The console (`interface/console.swf`, its font from
//! `fonts_console.swf`): the line being typed, the lines before it and the
//! reference picked, over everything.
//!
//! The movie's names are its own. Its class `Console` (in `_global`) has
//! `Show` and `Hide` (a slide; the instance's `Shown` and `Animating` say
//! where it is), `AddHistory`, `SetCurrentSelection`, `PreviousCommand` and
//! `NextCommand`. The instance's fields are `CommandEntry` (a text input,
//! given the focus by `Show`), `CommandHistory` and `CurrentSelection`.
//! On Enter the movie itself adds the line to the history, remembers it
//! (32 lines) and calls the game's `ExecuteCommand`; PageUp and PageDown
//! scroll the history. The movie takes neither the arrows nor the console
//! key: the game calls the two history functions and `Show`/`Hide`.
//!
//! # Sources
//!
//! `interface/console.swf` of the game's data: its names and the behaviour
//! above from reading its compiled ActionScript (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use std::time::{Duration, Instant};

use crate::menu::{Menu, UiKey, Value};

/// The movie.
pub const PATH: &str = "interface/console.swf";

const CLASS: &str = "_global.Console";
const FIELDS: &str = "_global.Console.ConsoleInstance";
/// The most of one answer handed to the movie, whose history holds as
/// many characters.
const MAX_ANSWER: usize = 8192;

/// The console.
pub struct ConsoleMenu {
    menu: Menu,
    /// Takes the input.
    open: bool,
    /// Drawn: open, or still sliding away.
    up: bool,
    /// The lines Enter gave, not yet taken.
    lines: Vec<String>,
    drawn: Option<Instant>,
}

/// The last [`MAX_ANSWER`] bytes of `text`, from a whole character.
fn tail(text: &str) -> &str {
    let mut from = text.len().saturating_sub(MAX_ANSWER);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

impl ConsoleMenu {
    pub fn new(menu: Menu) -> ConsoleMenu {
        ConsoleMenu {
            menu,
            open: false,
            up: false,
            lines: Vec::new(),
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Runs the console on another movie; its history is lost. Returns the
    /// old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.up = false;
        if self.open {
            self.open();
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open, or still sliding away.
    pub fn is_up(&self) -> bool {
        self.up
    }

    pub fn open(&mut self) {
        self.open = true;
        self.up = true;
        self.drawn = None;
        self.call("Show", &[]);
    }

    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.lines.clear();
            self.call("Hide", &[]);
        }
    }

    fn call(&mut self, function: &str, args: &[Value]) {
        self.menu.invoke(&format!("{CLASS}.{function}"), args);
    }

    /// A key, pressed and let go: Enter, the editing keys, the pages.
    pub fn key(&mut self, key: UiKey) {
        if self.open {
            self.menu.key(key, true);
            self.menu.key(key, false);
            self.handle_calls();
        }
    }

    pub fn text_input(&mut self, c: char) {
        if self.open {
            self.menu.text_input(c);
        }
    }

    /// The line entered before the one shown.
    pub fn previous(&mut self) {
        self.call("PreviousCommand", &[]);
    }

    /// The line entered after the one shown.
    pub fn next(&mut self) {
        self.call("NextCommand", &[]);
    }

    /// Adds `text` to the history, and shows its end.
    pub fn print(&mut self, text: &str) {
        if !text.is_empty() {
            let line = format!("{}\n", tail(text));
            self.call("AddHistory", &[Value::String(line)]);
        }
        let max = self.menu.get(&format!("{FIELDS}.CommandHistory.maxscroll"));
        self.menu
            .set(&format!("{FIELDS}.CommandHistory.scroll"), max);
    }

    /// The reference picked, shown above; "" for none.
    pub fn set_selection(&mut self, text: &str) {
        if self.text_of("CurrentSelection") != text {
            self.call("SetCurrentSelection", &[Value::String(text.to_owned())]);
        }
    }

    fn text_of(&mut self, field: &str) -> String {
        match self.menu.get(&format!("{FIELDS}.{field}.text")) {
            Value::String(s) => s.replace('\r', "\n"),
            _ => String::new(),
        }
    }

    /// The line being typed.
    pub fn entry(&mut self) -> String {
        self.text_of("CommandEntry")
    }

    /// The lines above it.
    pub fn history(&mut self) -> String {
        self.text_of("CommandHistory")
    }

    /// The picked reference's line.
    pub fn selection(&mut self) -> String {
        self.text_of("CurrentSelection")
    }

    /// The lines entered since the last take.
    pub fn take_lines(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: Duration) {
        if !self.up {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
        // The movie ignores `Show` and `Hide` while it slides, so the one
        // asked for then is asked again once it rests.
        let flag = |m: &mut Menu, name: &str| m.get(&format!("{FIELDS}.{name}")) == true.into();
        if flag(&mut self.menu, "Animating") {
            return;
        }
        match (self.open, flag(&mut self.menu, "Shown")) {
            (true, false) => self.call("Show", &[]),
            (false, true) => self.call("Hide", &[]),
            (false, false) => self.up = false,
            (true, true) => {}
        }
    }

    fn handle_calls(&mut self) {
        for call in self.menu.take_calls() {
            if call.name == "ExecuteCommand"
                // `GameDelegate` puts its callback's number first.
                && let Some(Value::String(line)) = call.args.get(1)
            {
                self.lines.push(line.clone());
            }
        }
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        if !self.up {
            return;
        }
        let interval = Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(Instant::now());
        self.menu.render();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_answer_is_cut_to_its_end_at_a_character() {
        assert_eq!(tail("short"), "short");
        let long = "é".repeat(MAX_ANSWER);
        let cut = tail(&long);
        assert!(cut.len() <= MAX_ANSWER && cut.len() > MAX_ANSWER - 2);
    }
}

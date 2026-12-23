//! The dialogue menu (`interface/dialoguemenu.swf`): the speaker's name
//! and subtitle, and the player's topic list.
//!
//! The movie's root clip is `DialogueMenu_mc`. What the game calls on it,
//! as seen through the bridge on the base game's movie:
//!
//! - `InitExtensions()` once, `SetSpeakerName(name)`,
//!   `ShowDialogueText(text)` / `HideDialogueText()` for the subtitle.
//! - `PopulateDialogueLists(text, isNew, index, …, selected)`: three
//!   arguments per topic, then one more (-1 here: no selection kept).
//!   The movie's `TopicList.entryList` then holds one object per topic
//!   with the clip (`Entry<clipIndex>`) that shows it.
//! - `ShowDialogueList(…)` brings the list up; `SetAllowProgress(true)`
//!   lets the player choose. `TopicList.moveSelectionUp()` / `Down()`
//!   move the selection and `onItemSelect()` chooses the selected topic.
//! - `StartHideMenu()` fades the menu out.
//!
//! And what the movie answers through `GameDelegate.call`:
//! `TopicClicked(index)` for a clicked topic, `CloseMenu` once it has
//! faded out, `SkipText` for a click while the speaker talks.
//!
//! # Sources
//!
//! `interface/dialoguemenu.swf` of the game's data: the names as the
//! running movie shows them through the bridge. Its compiled
//! ActionScript was read and compared with this module
//! (docs/clean-room.md, "The interface movies"); nothing of the movie's
//! code is here.

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

const ROOT: &str = "_root.DialogueMenu_mc";

/// The longest the fade-out may take before the menu closes without the
/// movie's word (its own fade lasts about half a second; a mod's movie
/// that never calls `CloseMenu` would leave the conversation open).
const FADE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// One line of the player's topic list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogueTopic {
    pub text: String,
    /// Not chosen before (the movie greys the others).
    pub new: bool,
}

/// What the player did in the dialogue menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogueEvent {
    /// Chose the topic at this index of the list last set.
    Topic(usize),
    /// Asked to leave the conversation (Tab or Escape).
    Leave,
    /// Asked to skip the line being said.
    Skip,
}

/// The dialogue menu.
pub struct DialogueMenu {
    menu: Menu,
    open: bool,
    /// The fade-out runs; the menu closes when the movie says so.
    closing: bool,
    /// How long the fade-out has run.
    closing_for: std::time::Duration,
    speaker: String,
    topics: Vec<DialogueTopic>,
    /// Whether the list is up (hidden while the speaker answers).
    list_shown: bool,
    events: Vec<DialogueEvent>,
    initialized: bool,
    /// The mouse went down on the exit button.
    exit_pressed: bool,
    drawn: Option<std::time::Instant>,
}

impl DialogueMenu {
    pub fn new(menu: Menu) -> DialogueMenu {
        DialogueMenu {
            menu,
            open: false,
            closing: false,
            closing_for: std::time::Duration::ZERO,
            speaker: String::new(),
            topics: Vec::new(),
            list_shown: false,
            events: Vec::new(),
            initialized: false,
            exit_pressed: false,
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    fn call(&mut self, function: &str, args: &[Value]) -> Value {
        self.menu.invoke(&format!("{ROOT}.{function}"), args)
    }

    /// Whether the menu is up (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The topics shown (empty while the speaker answers).
    pub fn topics(&self) -> &[DialogueTopic] {
        if self.list_shown { &self.topics } else { &[] }
    }

    /// Opens the menu for a conversation with `speaker`: no subtitle, no
    /// topics yet.
    pub fn open(&mut self, speaker: &str) {
        if !self.initialized {
            self.call("InitExtensions", &[]);
            self.call("SetPlatform", &[Value::Number(0.0), false.into()]);
            self.initialized = true;
        }
        self.open = true;
        self.speaker = speaker.to_string();
        self.closing = false;
        self.closing_for = std::time::Duration::ZERO;
        self.drawn = None;
        self.exit_pressed = false;
        self.topics.clear();
        self.list_shown = false;
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.menu
            .set(&format!("{ROOT}._alpha"), Value::Number(100.0));
        // The exit button (key art and its `$Exit` label come with the
        // movie once the platform is set) shows with the topic list only.
        self.show_exit(false);
        self.call("SetSpeakerName", &[Value::String(speaker.to_string())]);
        self.call("HideDialogueText", &[]);
        self.call("PopulateDialogueLists", &[Value::Number(-1.0)]);
    }

    fn show_exit(&mut self, shown: bool) {
        self.menu
            .set(&format!("{ROOT}.ExitButton._visible"), shown.into());
    }

    /// Shows `text` as the speaker's subtitle (empty: hides it).
    pub fn subtitle(&mut self, text: &str) {
        if text.is_empty() {
            self.call("HideDialogueText", &[]);
        } else {
            self.call("ShowDialogueText", &[Value::String(text.to_string())]);
        }
    }

    /// Shows the player's topic list.
    pub fn set_topics(&mut self, topics: &[DialogueTopic]) {
        let mut args = Vec::with_capacity(topics.len() * 3 + 1);
        for (i, t) in topics.iter().enumerate() {
            args.push(Value::String(t.text.clone()));
            args.push(t.new.into());
            args.push(Value::Number(i as f64));
        }
        args.push(Value::Number(-1.0));
        self.call("PopulateDialogueLists", &args);
        self.call("ShowDialogueList", &[false.into(), false.into()]);
        self.call("SetAllowProgress", &[true.into()]);
        // With the keyboard platform set the list starts with nothing
        // selected; Enter chooses the first topic until an arrow moves it.
        let selected = format!("{ROOT}.TopicList.selectedIndex");
        if !topics.is_empty() && self.menu.get(&selected) != Value::Number(0.0) {
            self.menu.set(&selected, Value::Number(0.0));
        }
        self.topics = topics.to_vec();
        self.list_shown = !topics.is_empty();
        self.show_exit(self.list_shown);
    }

    /// Starts the fade-out; the menu is closed when it ends.
    pub fn close(&mut self) {
        if self.open && !self.closing {
            self.closing = true;
            self.closing_for = std::time::Duration::ZERO;
            self.list_shown = false;
            self.show_exit(false);
            self.call("StartHideMenu", &[]);
        }
    }

    /// Takes the menu down without the movie (its scripts were stopped),
    /// as a player leaving the conversation.
    pub fn abandon(&mut self) {
        if self.open {
            self.finish_close();
            self.events.push(DialogueEvent::Leave);
        }
    }

    /// Runs the movie and handles its calls; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
        if self.closing {
            self.closing_for += dt;
            if self.closing_for >= FADE_TIMEOUT {
                self.finish_close();
            }
        }
    }

    fn finish_close(&mut self) {
        self.open = false;
        self.closing = false;
        self.menu.set(&format!("{ROOT}._visible"), false.into());
    }

    fn handle_calls(&mut self) {
        for c in self.menu.take_calls() {
            match event(&c, self.topics.len()) {
                Some(Call::Topic(i)) if self.list_shown => {
                    // The speaker answers: the list waits.
                    self.list_shown = false;
                    self.show_exit(false);
                    self.events.push(DialogueEvent::Topic(i));
                }
                Some(Call::Skip) => self.events.push(DialogueEvent::Skip),
                Some(Call::Closed) if self.closing => self.finish_close(),
                _ => {}
            }
        }
    }

    /// How many topics the list on show has (none: no list is shown, or
    /// one was chosen from).
    pub fn topic_count(&self) -> usize {
        if self.open && !self.closing && self.list_shown {
            self.topics.len()
        } else {
            0
        }
    }

    /// Chooses topic `index` of the list shown, as if the player had
    /// (scripted runs).
    pub fn choose(&mut self, index: usize) {
        if self.open && !self.closing && self.list_shown && index < self.topics.len() {
            self.list_shown = false;
            self.show_exit(false);
            self.events.push(DialogueEvent::Topic(index));
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<DialogueEvent> {
        std::mem::take(&mut self.events)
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

    /// A key while the menu is open. The movie's own keyboard path relies
    /// on the game's input routing, so the keys call what it would: Up
    /// and Down move the list's selection, Enter/E choose the selected
    /// topic, Tab/Escape ask to leave.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open || self.closing || !down {
            return;
        }
        let listed = !self.topics().is_empty();
        match key {
            UiKey::Tab | UiKey::Escape => self.events.push(DialogueEvent::Leave),
            UiKey::Enter | UiKey::Space | UiKey::Letter('e') if !listed => {
                self.events.push(DialogueEvent::Skip)
            }
            UiKey::Down if listed => {
                self.call("TopicList.moveSelectionDown", &[]);
            }
            UiKey::Up if listed => {
                self.call("TopicList.moveSelectionUp", &[]);
            }
            UiKey::Enter | UiKey::Space | UiKey::Letter('e') => {
                self.call("onItemSelect", &[]);
                self.handle_calls();
            }
            _ => {}
        }
    }

    /// The mouse. The exit button is the game's, not the movie's (it
    /// has no handler of its own: a press anywhere else chooses the
    /// selected topic): a click that goes down and up on it, while the
    /// list is up, asks to leave, and the movie does not see it.
    pub fn mouse(&mut self, m: UiMouse) {
        if !self.open || self.closing {
            return;
        }
        match m {
            UiMouse::Down { x, y } if self.list_shown && self.on_exit_button(x, y) => {
                self.exit_pressed = true;
                return;
            }
            UiMouse::Up { x, y } if self.exit_pressed => {
                self.exit_pressed = false;
                if self.list_shown && self.on_exit_button(x, y) {
                    self.events.push(DialogueEvent::Leave);
                }
                return;
            }
            UiMouse::Move { .. } | UiMouse::Wheel { .. } => {}
            _ => self.exit_pressed = false,
        }
        self.menu.mouse(m);
        self.handle_calls();
    }

    fn on_exit_button(&mut self, x: f64, y: f64) -> bool {
        self.menu
            .clip_rect(&format!("{ROOT}.ExitButton"))
            .is_some_and(|(x0, y0, x1, y1)| x >= x0 && x <= x1 && y >= y0 && y <= y1)
    }

    /// Runs the menu on another movie (the base game's, when a mod's
    /// misbehaves). The conversation shows again on it without its
    /// subtitle. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if self.open {
            let (topics, shown) = (std::mem::take(&mut self.topics), self.list_shown);
            let speaker = self.speaker.clone();
            self.open(&speaker);
            if shown {
                self.set_topics(&topics);
            }
        }
        old
    }
}

enum Call {
    Topic(usize),
    Skip,
    Closed,
}

/// What a `GameDelegate` call of the movie means, for a list of `count`
/// topics. `GameDelegate.call` sends (name, request id, args…).
fn event(call: &UiCall, count: usize) -> Option<Call> {
    match call.name.as_str() {
        "TopicClicked" => match call.args.get(1) {
            Some(Value::Number(n)) if *n >= 0.0 && (*n as usize) < count => {
                Some(Call::Topic(*n as usize))
            }
            _ => None,
        },
        "SkipText" => Some(Call::Skip),
        "CloseMenu" => Some(Call::Closed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::UiAssets;
    use crate::patch::{TAG_DO_ACTION, build_movie, tag};
    use ruffle_render::backend::ViewportDimensions;

    /// A movie with no script at all: it never calls `CloseMenu`.
    fn silent_menu() -> DialogueMenu {
        let movie = build_movie(10, 640, 480, &[tag(TAG_DO_ACTION, &[0])]);
        let assets = UiAssets::new(move |p| (p == "interface/test.swf").then(|| movie.clone()));
        let renderer = ruffle_render::backend::null::NullRenderer::new(ViewportDimensions {
            width: 640,
            height: 480,
            scale_factor: 1.0,
        });
        let menu =
            Menu::load(assets, "interface/test.swf", Box::new(renderer), (640, 480)).expect("load");
        DialogueMenu::new(menu)
    }

    #[test]
    fn a_fade_the_movie_never_finishes_closes_after_the_timeout() {
        use std::time::Duration;
        let mut d = silent_menu();
        d.open("Hulda");
        d.close();
        assert!(d.is_open());
        for _ in 0..80 {
            d.update(Duration::from_millis(33));
        }
        assert!(d.is_open(), "2.6 s: still fading");
        for _ in 0..20 {
            d.update(Duration::from_millis(33));
        }
        assert!(!d.is_open(), "3.3 s: closed without the movie's word");
        // And it opens again, with a fresh fade.
        d.open("Saadia");
        assert!(d.is_open());
        d.close();
        d.update(Duration::from_millis(33));
        assert!(d.is_open());
    }

    fn call(name: &str, args: &[f64]) -> UiCall {
        UiCall {
            name: name.into(),
            args: args.iter().map(|n| Value::Number(*n)).collect(),
        }
    }

    #[test]
    fn movie_calls_map_to_events() {
        assert!(matches!(
            event(&call("TopicClicked", &[7.0, 2.0]), 3),
            Some(Call::Topic(2))
        ));
        // An index outside the list is not a topic.
        assert!(event(&call("TopicClicked", &[7.0, 3.0]), 3).is_none());
        assert!(event(&call("TopicClicked", &[7.0, -1.0]), 3).is_none());
        assert!(event(&call("TopicClicked", &[7.0]), 3).is_none());
        assert!(matches!(
            event(&call("SkipText", &[1.0]), 0),
            Some(Call::Skip)
        ));
        assert!(matches!(
            event(&call("CloseMenu", &[1.0]), 0),
            Some(Call::Closed)
        ));
        assert!(event(&call("PlaySound", &[1.0]), 0).is_none());
    }
}

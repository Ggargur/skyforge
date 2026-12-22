//! The sleep and wait menu (`interface/sleepwaitmenu.swf`): the question,
//! the current time, a slider from 1 to 24 hours and two buttons.
//!
//! The movie's names are its own, read in our UI runtime from the running
//! movie (the members of its clips, the calls it made): its root clip
//! `SleepWaitMenu_mc` has `SetSleeping(bool)` (which question it asks),
//! `SetCurrentTime(text)`, the slider `HoursSlider` (its `value`) over the
//! text `HoursText`, and `bDisableControls`, which it sets itself once OK
//! is pressed (the slider and OK stop; Cancel goes on working). It calls
//! the game with `OK(hours)` and `Cancel`, on Enter and on Tab and from its
//! buttons. `SetPlatform(0, false)` shows the mouse buttons.
//! TODO(unverified): no public source for these names was found.
//!
//! The movie has no fade of its own, so it closes at once.
//!
//! # Sources
//!
//! `interface/sleepwaitmenu.swf` of the game's data. The module was
//! written from the running movie alone. Later its compiled
//! ActionScript was read and compared with it (docs/clean-room.md, "The
//! interface movies"); nothing of the movie's code is here.

use crate::menu::{Menu, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/sleepwaitmenu.swf";

const MC: &str = "_root.SleepWaitMenu_mc";

/// The most hours the slider goes to.
pub const MAX_HOURS: u32 = 24;

/// What the player did in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepWaitEvent {
    /// OK: sleep or wait this many hours (1 to [`MAX_HOURS`]).
    Start(u32),
    /// Cancel: before or while the hours pass.
    Cancel,
}

/// The sleep and wait menu.
pub struct SleepWaitMenu {
    menu: Menu,
    open: bool,
    initialized: bool,
    sleeping: bool,
    time: String,
    events: Vec<SleepWaitEvent>,
    drawn: Option<std::time::Instant>,
}

/// The hours the movie sent with `OK`: the last number of the call (the
/// one before it counts the calls), in range.
fn hours_of(args: &[Value]) -> Option<u32> {
    match args.last() {
        Some(Value::Number(n)) if n.is_finite() => Some((n.round().max(1.0) as u32).min(MAX_HOURS)),
        _ => None,
    }
}

impl SleepWaitMenu {
    pub fn new(menu: Menu) -> SleepWaitMenu {
        SleepWaitMenu {
            menu,
            open: false,
            initialized: false,
            sleeping: false,
            time: String::new(),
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
            let (sleeping, time) = (self.sleeping, self.time.clone());
            self.open(sleeping, &time);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether it asks how long to rest (a bed) rather than to wait.
    pub fn sleeping(&self) -> bool {
        self.sleeping
    }

    /// Shows the menu, asking about sleeping or waiting, the slider at one
    /// hour.
    pub fn open(&mut self, sleeping: bool, time: &str) {
        if !self.initialized {
            self.menu.invoke("_root.InitExtensions", &[]);
            self.menu
                .invoke("_root.SetPlatform", &[Value::Number(0.0), false.into()]);
            self.initialized = true;
        }
        self.sleeping = sleeping;
        self.open = true;
        self.drawn = None;
        self.events.clear();
        self.menu
            .set(&format!("{MC}.bDisableControls"), false.into());
        self.menu
            .invoke(&format!("{MC}.SetSleeping"), &[sleeping.into()]);
        self.set_time(time);
        self.set_hours(1);
        self.menu.set(&format!("{MC}._visible"), true.into());
        // The movie is kept between openings, its keyboard focus with it:
        // Tab moves it between the slider and Cancel, where Enter cancels.
        self.menu.invoke(
            "Selection.setFocus",
            &[Value::String(
                "_level0.SleepWaitMenu_mc.HoursSlider".to_owned(),
            )],
        );
        self.menu.take_calls();
    }

    /// The date and time shown over the slider.
    pub fn set_time(&mut self, time: &str) {
        self.time = time.to_owned();
        self.menu.invoke(
            &format!("{MC}.SetCurrentTime"),
            &[Value::String(time.to_owned())],
        );
    }

    /// Puts the slider and its number at `hours` (the hours still to pass).
    pub fn set_hours(&mut self, hours: u32) {
        let hours = hours.min(MAX_HOURS);
        self.menu.set(
            &format!("{MC}.HoursSlider.value"),
            Value::Number(f64::from(hours)),
        );
        self.menu.set(
            &format!("{MC}.HoursText.text"),
            Value::String(hours.to_string()),
        );
    }

    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.events.clear();
        self.menu.set(&format!("{MC}._visible"), false.into());
    }

    /// Closes a menu whose movie no longer works, as Cancel would.
    pub(crate) fn give_up(&mut self) {
        if self.open {
            self.close();
            self.events.push(SleepWaitEvent::Cancel);
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<SleepWaitEvent> {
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
                "OK" => {
                    if let Some(h) = hours_of(&call.args) {
                        self.events.push(SleepWaitEvent::Start(h));
                    }
                }
                "Cancel" => self.events.push(SleepWaitEvent::Cancel),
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

    /// A key: the movie's own (the arrows, Enter, Tab), E as Enter and
    /// Escape as Tab.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        let key = match key {
            UiKey::Letter('e') => UiKey::Enter,
            UiKey::Escape => UiKey::Tab,
            other => other,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hours_of_ok_are_its_last_number_in_range() {
        let n = Value::Number;
        assert_eq!(hours_of(&[n(17.0), n(8.0)]), Some(8));
        assert_eq!(hours_of(&[n(17.0), n(99.0)]), Some(MAX_HOURS));
        assert_eq!(hours_of(&[n(17.0), n(-3.0)]), Some(1));
        assert_eq!(hours_of(&[n(f64::NAN)]), None);
        assert_eq!(hours_of(&[]), None);
    }
}

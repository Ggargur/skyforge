//! The help messages scripts show (`Message.ShowAsHelpMessage`), as the CK
//! wiki's page of it describes: one per input event, on screen for
//! `duration` seconds (0 or less: until the event), again every `interval`
//! up to `times`, and gone for good once the player performs the event,
//! until `ResetHelpMessage`. Not saved: a load forgets them.
//!
//! The text's input tags (`[Activate]`) become the bound key's name.
//!
//! TODO(unverified): that the game keeps none of this in its saves; that
//! `interval` is the gap after a showing ends; that `times` 0 or less is
//! no limit (the Fallout 4 wiki says so of its own function).

use std::collections::HashSet;

use crate::controls::{ControlMap, Device, WHEEL_DOWN, WHEEL_UP};

/// Messages waiting or showing at most (mods' scripts may ask for any).
const MAX_MESSAGES: usize = 16;
/// Events remembered as performed, and the length of an event's name.
const MAX_DONE: usize = 256;
const MAX_EVENT: usize = 64;

struct Entry {
    event: String,
    text: String,
    duration: f32,
    interval: f32,
    /// Showings left; None is no limit.
    left: Option<u32>,
    showing: bool,
    /// Seconds left of the showing or of the gap.
    timer: f32,
}

/// The help messages of a game session.
#[derive(Default)]
pub struct HelpMessages {
    list: Vec<Entry>,
    done: HashSet<String>,
}

impl HelpMessages {
    pub fn show(&mut self, event: &str, text: &str, duration: f32, interval: f32, times: i32) {
        let event = event.to_ascii_lowercase();
        if event.len() > MAX_EVENT
            || text.is_empty()
            || self.done.contains(&event)
            || self.list.len() >= MAX_MESSAGES
            || self.list.iter().any(|e| e.event == event)
        {
            return;
        }
        self.list.push(Entry {
            event,
            text: text.to_owned(),
            duration,
            interval: interval.max(0.0),
            left: u32::try_from(times).ok().filter(|&n| n > 0),
            showing: true,
            timer: duration,
        });
    }

    /// `ResetHelpMessage`: the event is free for a message again, the same
    /// or another, so one still listed for it goes. (The game's scripts
    /// reset an event right before they show its next message, and end a
    /// quest's messages with a reset alone.)
    pub fn reset(&mut self, event: &str) {
        let event = event.to_ascii_lowercase();
        self.list.retain(|e| e.event != event);
        self.done.remove(&event);
    }

    /// The player did `event`: its message goes, for good.
    pub fn performed(&mut self, event: &str) {
        let event = event.to_ascii_lowercase();
        let before = self.list.len();
        self.list.retain(|e| e.event != event);
        if self.list.len() != before && self.done.len() < MAX_DONE {
            self.done.insert(event);
        }
    }

    /// Lets `dt` seconds pass; the text on screen now.
    pub fn update(&mut self, dt: f32) -> Option<&str> {
        self.list.retain_mut(|e| {
            // Until the event: nothing to count.
            if e.duration.is_nan() || e.duration <= 0.0 {
                return true;
            }
            e.timer -= dt;
            if e.timer > 0.0 {
                return true;
            }
            if e.showing {
                e.left = e.left.map(|n| n - 1);
                e.showing = false;
                e.timer = e.interval;
                e.left != Some(0)
            } else {
                e.showing = true;
                e.timer = e.duration;
                true
            }
        });
        let showing = self.list.iter().find(|e| e.showing);
        showing.map(|e| e.text.as_str())
    }
}

/// `text` with each `[Event]` tag of a bound event replaced by the name
/// of what is bound to it. No brackets are left around the name: the movie
/// would read them as a tag of its own.
pub fn with_key_names(text: &str, map: &ControlMap) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once('[') {
        let Some((event, after)) = tail.split_once(']') else {
            break;
        };
        out.push_str(head);
        out.push_str(&bound_name(map, event).unwrap_or_else(|| event.to_owned()));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The gameplay event's key, else that of the first context that has the
/// event bound (the menus' own, as the help topics name them).
fn bound_name(map: &ControlMap, event: &str) -> Option<String> {
    let binding = map.contexts.iter().flatten().find(|b| {
        b.event.eq_ignore_ascii_case(event) && !(b.keyboard.is_empty() && b.mouse.is_empty())
    })?;
    let first = |d| binding.chords(d).iter().find_map(|c| c.first().copied());
    if let Some(code) = first(Device::Keyboard) {
        return key_name(code);
    }
    first(Device::Mouse).map(|code| match code {
        0 => "Left Mouse".into(),
        1 => "Right Mouse".into(),
        WHEEL_UP | WHEEL_DOWN => "Mouse Wheel".into(),
        // What the file binds looking and the cursor to: moving it.
        0x0a => "Mouse".into(),
        _ => format!("Mouse {}", u32::from(code) + 1),
    })
}

/// A DirectInput scan code's key as a US keyboard labels it.
fn key_name(code: u16) -> Option<String> {
    const ROWS: [(u16, &str); 4] = [
        (0x02, "1234567890"),
        (0x10, "QWERTYUIOP"),
        (0x1e, "ASDFGHJKL"),
        (0x2c, "ZXCVBNM"),
    ];
    for (start, row) in ROWS {
        if let Some(c) = code
            .checked_sub(start)
            .and_then(|i| row.chars().nth(usize::from(i)))
        {
            return Some(c.to_string());
        }
    }
    let name = match code {
        0x0f => "Tab",
        0x1c => "Enter",
        0x1d => "Ctrl",
        0x2a => "Shift",
        0x38 => "Alt",
        0x39 => "Space",
        0x3a => "Caps Lock",
        _ => return None,
    };
    Some(name.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_repeats_until_its_times_are_up() {
        let mut h = HelpMessages::default();
        h.show("Jump", "Jump up", 5.0, 10.0, 2);
        assert_eq!(h.update(4.0), Some("Jump up"));
        assert_eq!(h.update(2.0), None);
        assert_eq!(h.update(10.0), Some("Jump up"));
        assert_eq!(h.update(6.0), None);
        assert_eq!(h.update(60.0), None);
        assert!(h.list.is_empty());
    }

    #[test]
    fn performing_the_event_ends_it_until_a_reset() {
        let mut h = HelpMessages::default();
        h.show("Jump", "Jump up", 0.0, 0.0, 0);
        assert_eq!(h.update(1000.0), Some("Jump up"));
        h.performed("jump");
        assert_eq!(h.update(0.0), None);
        h.show("Jump", "Jump up", 0.0, 0.0, 0);
        assert_eq!(h.update(0.0), None);
        h.reset("JUMP");
        h.show("Jump", "Jump up", 0.0, 0.0, 0);
        assert_eq!(h.update(0.0), Some("Jump up"));
    }

    #[test]
    fn a_reset_makes_way_for_another_message_of_the_event() {
        let mut h = HelpMessages::default();
        h.show("Activate", "Wait", 60.0, 0.0, 1);
        h.show("Activate", "Reel in", 60.0, 0.0, 1);
        assert_eq!(h.update(1.0), Some("Wait"));
        h.reset("Activate");
        h.show("Activate", "Reel in", 60.0, 0.0, 1);
        assert_eq!(h.update(1.0), Some("Reel in"));
        h.reset("Activate");
        assert_eq!(h.update(0.0), None);
    }

    #[test]
    fn scripts_cannot_grow_it() {
        let mut h = HelpMessages::default();
        for i in 0..100 {
            h.show(&format!("e{i}"), "t", 1.0, 1.0, 1);
        }
        h.show(&"x".repeat(1000), "t", 1.0, 1.0, 1);
        assert_eq!(h.list.len(), MAX_MESSAGES);
    }

    #[test]
    fn input_tags_become_key_names() {
        let map = ControlMap::default();
        assert_eq!(
            with_key_names("[Jump], [Activate], [Nothing] [open", &map),
            "Space, E, Nothing [open"
        );
        let map = ControlMap::parse("Turn\t0xff\t0xa\t0xff\nZoom\t0xff\t0x8\t0xff\n");
        assert_eq!(with_key_names("[Turn], [Zoom]", &map), "Mouse, Mouse Wheel");
    }
}

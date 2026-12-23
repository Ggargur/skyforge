//! Message boxes (`interface/messagebox.swf`): `Debug.MessageBox` and
//! `Message.Show` from Papyrus.
//!
//! The movie's root clip is `MessageMenu`. The game fills it through
//! `gfx.io.GameDelegate` callbacks (`setMessageText(text, isHtml)`,
//! `setButtons(label, …)`), and the movie answers with
//! `GameDelegate.call("buttonPress", [index])` when a button is clicked or
//! chosen with the keyboard.
//!
//! # Sources
//!
//! `interface/messagebox.swf` of the game's data: the names from
//! SkyUI's open-source AS2, the SKSE Scaleform docs and the running
//! movie. Its compiled ActionScript was read and compared with this
//! module (docs/clean-room.md, "The interface movies"); nothing of the
//! movie's code is here.

use std::collections::VecDeque;

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

const ROOT: &str = "_root.MessageMenu";

/// One message box to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRequest {
    pub text: String,
    /// Button labels; at least one (`Ok` when empty).
    pub buttons: Vec<String>,
    /// The `Message.Show` that waits for this box's answer, and takes it.
    pub ticket: Option<u64>,
}

/// The button the player chose for a shown message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageAnswer {
    pub request: MessageRequest,
    pub button: usize,
}

/// The message box menu: one message open at a time, the rest queued.
pub struct MessageBox {
    menu: Menu,
    open: Option<MessageRequest>,
    queue: VecDeque<MessageRequest>,
    answers: Vec<MessageAnswer>,
    initialized: bool,
    /// When the box was last drawn.
    drawn: Option<std::time::Instant>,
}

impl MessageBox {
    pub fn new(menu: Menu) -> MessageBox {
        MessageBox {
            menu,
            open: None,
            queue: VecDeque::new(),
            answers: Vec::new(),
            initialized: false,
            drawn: None,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Shows `text` with `buttons` now, or after the open ones.
    pub fn show(&mut self, text: &str, buttons: &[&str]) {
        self.push(None, text, buttons);
    }

    /// [`MessageBox::show`] for the question `ticket`: its answer carries
    /// it.
    pub fn ask(&mut self, ticket: u64, text: &str, buttons: &[&str]) {
        self.push(Some(ticket), text, buttons);
    }

    fn push(&mut self, ticket: Option<u64>, text: &str, buttons: &[&str]) {
        let mut buttons: Vec<String> = buttons.iter().map(|b| b.to_string()).collect();
        if buttons.is_empty() {
            buttons.push("Ok".into());
        }
        self.queue.push_back(MessageRequest {
            text: text.to_string(),
            buttons,
            ticket,
        });
        if self.open.is_none() {
            self.open_next();
        }
    }

    /// Takes down the open message and drops the queued ones and the
    /// answers not taken.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.answers.clear();
        if self.open.take().is_some() {
            self.menu.set(&format!("{ROOT}._visible"), false.into());
        }
    }

    /// Takes down the open message without the movie (its scripts were
    /// stopped), answered with its last button: the one that declines, in
    /// the game's own questions. The queued ones wait for another movie
    /// ([`MessageBox::replace_menu`]).
    pub fn dismiss(&mut self) {
        if let Some(request) = self.open.take() {
            self.decline(request);
            self.menu.set(&format!("{ROOT}._visible"), false.into());
        }
    }

    /// Answers the queued messages with their last button, unseen: there
    /// is no movie to show them on.
    pub(crate) fn decline_queued(&mut self) {
        while let Some(request) = self.queue.pop_front() {
            self.decline(request);
        }
    }

    fn decline(&mut self, request: MessageRequest) {
        let button = request.buttons.len().saturating_sub(1);
        self.answers.push(MessageAnswer { request, button });
    }

    /// Whether a message is shown (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The message shown now.
    pub fn current(&self) -> Option<&MessageRequest> {
        self.open.as_ref()
    }

    /// Whether messages wait behind the open one.
    pub(crate) fn has_queued(&self) -> bool {
        !self.queue.is_empty()
    }

    fn open_next(&mut self) {
        // A stopped movie shows nothing: the message waits for another,
        // rather than being declined unseen.
        if self.menu.overran() {
            return;
        }
        let Some(req) = self.queue.pop_front() else {
            return;
        };
        // A new message is drawn on the next render.
        self.drawn = None;
        if !self.initialized {
            self.menu.invoke(&format!("{ROOT}.InitExtensions"), &[]);
            self.initialized = true;
        }
        self.menu.delegate(
            "setMessageText",
            &[Value::String(req.text.clone()), false.into()],
        );
        let labels: Vec<Value> = req.buttons.iter().cloned().map(Value::String).collect();
        // The first argument is not a label (the movie reads labels from
        // the second on).
        let mut args = vec![Value::Bool(false)];
        args.extend(labels);
        self.menu.delegate("setButtons", &args);
        self.menu.set(&format!("{ROOT}._visible"), true.into());
        self.open = Some(req);
    }

    /// Runs the movie and handles its calls; call once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if self.open.is_none() {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
    }

    /// Answers the open message from the movie's calls; whether it did.
    fn handle_calls(&mut self) -> bool {
        let Some(button) = answer(&self.menu.take_calls()) else {
            return false;
        };
        if let Some(request) = self.open.take() {
            self.answers.push(MessageAnswer { request, button });
            self.menu.set(&format!("{ROOT}._visible"), false.into());
            self.open_next();
        }
        true
    }

    /// Runs the box on another movie of the menu (the base game's, when
    /// a mod's misbehaves): the open message shows again on it, ahead of
    /// the queued ones. Returns the old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        self.initialized = false;
        if let Some(open) = self.open.take() {
            self.queue.push_front(open);
        }
        self.open_next();
        old
    }

    /// Answers since the last take.
    pub fn take_answers(&mut self) -> Vec<MessageAnswer> {
        std::mem::take(&mut self.answers)
    }

    /// Draws the open message (nothing when none is open), at most at
    /// the movie's frame rate: its animations change no faster, and the
    /// box covers the whole window's texture.
    pub fn render(&mut self) {
        if self.open.is_none() {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key while a message is open. The movie gets it first; Enter (the
    /// focused button), Escape (the last button) and Tab/Left/Right (focus)
    /// are then done on the movie's buttons the way the mouse would,
    /// since its keyboard path relies on the game's own input routing.
    ///
    /// Escape leaves a script's question of several buttons up: its last
    /// button is often no way out ("No", "Yes" of `Dragonborn.esm`'s
    /// `DLC2AltarSkillName*MSG`, which costs perks and a dragon soul).
    /// TODO(unverified): what Escape does there in the original.
    pub fn key(&mut self, key: UiKey, down: bool) {
        let Some(open) = &self.open else { return };
        let count = open.buttons.len();
        let must_choose = open.ticket.is_some() && count > 1;
        self.menu.key(key, down);
        // A movie whose own keyboard handling works answered already.
        if self.handle_calls() || !down {
            return;
        }
        let focused = self.focused().unwrap_or(0).min(count.saturating_sub(1));
        match key {
            UiKey::Enter | UiKey::Space => {
                self.menu.click(&button(focused));
                self.handle_calls();
            }
            UiKey::Escape if must_choose => {}
            UiKey::Escape => {
                self.menu.click(&button(count.saturating_sub(1)));
                self.handle_calls();
            }
            UiKey::Tab | UiKey::Right | UiKey::Down => self.focus((focused + 1) % count),
            UiKey::Left | UiKey::Up => self.focus((focused + count - 1) % count),
            _ => {}
        }
    }

    /// The button with keyboard focus.
    fn focused(&mut self) -> Option<usize> {
        match self.menu.invoke("Selection.getFocus", &[]) {
            Value::String(s) => s.rsplit_once(".Button")?.1.parse().ok(),
            _ => None,
        }
    }

    fn focus(&mut self, index: usize) {
        self.menu
            .invoke("Selection.setFocus", &[Value::String(button(index))]);
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open.is_some() {
            self.menu.mouse(m);
        }
    }
}

/// The button the first `buttonPress` among `calls` chose. Later ones in
/// the same batch are for a message that is no longer open (one key can
/// reach the movie's own handling and the click fallback), so they are
/// not answers for the next message.
fn answer(calls: &[UiCall]) -> Option<usize> {
    let call = calls.iter().find(|c| c.name == "buttonPress")?;
    // GameDelegate.call sends (name, request id, args…).
    Some(match call.args.get(1) {
        Some(Value::Number(n)) if *n >= 0.0 => *n as usize,
        _ => 0,
    })
}

/// The movie's clip for button `index`.
fn button(index: usize) -> String {
    format!("{ROOT}.Buttons.Button{index}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(button: f64) -> UiCall {
        UiCall {
            name: "buttonPress".into(),
            args: vec![Value::Number(0.0), Value::Number(button)],
        }
    }

    #[test]
    fn one_batch_of_calls_answers_one_message() {
        let other = UiCall {
            name: "PlaySound".into(),
            args: Vec::new(),
        };
        assert_eq!(answer(std::slice::from_ref(&other)), None);
        assert_eq!(answer(&[other, press(1.0), press(0.0)]), Some(1));
        assert_eq!(
            answer(&[UiCall {
                name: "buttonPress".into(),
                args: vec![Value::Number(0.0), Value::Number(-3.0)],
            }]),
            Some(0)
        );
    }
}

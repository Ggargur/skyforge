//! Message boxes (`interface/messagebox.swf`): `Debug.MessageBox` and
//! `Message.Show` from Papyrus.
//!
//! The movie's root clip is `MessageMenu`. The game fills it through
//! `gfx.io.GameDelegate` callbacks (`setMessageText(text, isHtml)`,
//! `setButtons(label, …)`), and the movie answers with
//! `GameDelegate.call("buttonPress", [index])` when a button is clicked or
//! chosen with the keyboard.

use std::collections::VecDeque;

use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

const ROOT: &str = "_root.MessageMenu";

/// One message box to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRequest {
    pub text: String,
    /// Button labels; at least one (`Ok` when empty).
    pub buttons: Vec<String>,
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
}

impl MessageBox {
    pub fn new(menu: Menu) -> MessageBox {
        MessageBox {
            menu,
            open: None,
            queue: VecDeque::new(),
            answers: Vec::new(),
            initialized: false,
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
        let mut buttons: Vec<String> = buttons.iter().map(|b| b.to_string()).collect();
        if buttons.is_empty() {
            buttons.push("Ok".into());
        }
        self.queue.push_back(MessageRequest {
            text: text.to_string(),
            buttons,
        });
        if self.open.is_none() {
            self.open_next();
        }
    }

    /// Whether a message is shown (it takes the keyboard and mouse).
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The message shown now.
    pub fn current(&self) -> Option<&MessageRequest> {
        self.open.as_ref()
    }

    fn open_next(&mut self) {
        let Some(req) = self.queue.pop_front() else {
            return;
        };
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
        for call in self.menu.take_calls() {
            self.handle(call);
        }
    }

    fn handle(&mut self, call: UiCall) {
        if call.name != "buttonPress" {
            return;
        }
        // GameDelegate.call sends (name, request id, args…).
        let button = match call.args.get(1) {
            Some(Value::Number(n)) if *n >= 0.0 => *n as usize,
            _ => 0,
        };
        if let Some(request) = self.open.take() {
            self.answers.push(MessageAnswer { request, button });
            self.menu.set(&format!("{ROOT}._visible"), false.into());
            self.open_next();
        }
    }

    /// Answers since the last take.
    pub fn take_answers(&mut self) -> Vec<MessageAnswer> {
        std::mem::take(&mut self.answers)
    }

    /// Draws the open message (nothing when none is open).
    pub fn render(&mut self) {
        if self.open.is_some() {
            self.menu.render();
        }
    }

    /// A key while a message is open. The movie gets it first; Enter (the
    /// focused button), Escape (the last button) and Tab/Left/Right (focus)
    /// are then done on the movie's buttons the way the mouse would,
    /// since its keyboard path relies on the game's own input routing.
    pub fn key(&mut self, key: UiKey, down: bool) {
        let Some(open) = &self.open else { return };
        let count = open.buttons.len();
        self.menu.key(key, down);
        if !down {
            return;
        }
        let focused = self.focused().unwrap_or(0).min(count.saturating_sub(1));
        match key {
            UiKey::Enter | UiKey::Space => {
                self.menu.click(&button(focused));
            }
            UiKey::Escape => {
                self.menu.click(&button(count.saturating_sub(1)));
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

/// The movie's clip for button `index`.
fn button(index: usize) -> String {
    format!("{ROOT}.Buttons.Button{index}")
}

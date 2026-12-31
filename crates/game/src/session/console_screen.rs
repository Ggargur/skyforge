//! The console in the game ([`sky_ui::console_menu`]): its keys and the
//! lines it gives to the command layer ([`Session::console`]).
//!
//! The console key is the control map's `Console` (a place on the
//! keyboard, not a character) and opens and closes it (UESP
//! "Skyrim:Console"). Escape closes it too, TODO(unverified): neither that
//! page nor the movie says so. Open, it has every key: what it types comes from the
//! keyboard's layout, the rest does nothing, and none reaches the game or
//! the menu under it. The world stands still (UESP, same page: it pauses
//! scenes and dialogue).

use sky_ui::{UiKey, UiLayer};
use winit::keyboard::KeyCode;

use super::{Key, Session};
use crate::audio::AudioOut;
use crate::controls::{ControlMap, Device, GAMEPLAY, scan_code};
use crate::ui::KeyRouter;

/// The key, when it is the console's: `keys` then keeps it from the game
/// and the other menus until it is let go.
///
/// A menu's text field keeps the console key for its character while the
/// console is closed. TODO(unverified): what the original does there.
pub(crate) fn console_key(
    ui: &mut UiLayer,
    map: &ControlMap,
    keys: &mut KeyRouter,
    k: Key,
) -> bool {
    let toggles = scan_code(k.code)
        .is_some_and(|scan| map.binds(GAMEPLAY, Device::Keyboard, scan, "Console"));
    let open = ui.console_open();
    if !open {
        if !(toggles && k.pressed && !k.repeat) || ui.field_wants_text() || ui.console().is_none() {
            return false;
        }
        // The menu under it gets no release of what it holds.
        for held in keys.focus_lost() {
            ui.key(held, false);
        }
        keys.swallow(k.code);
        if let Some(console) = ui.console() {
            console.open();
        }
        return true;
    }
    if !k.pressed {
        return false;
    }
    if !k.repeat {
        keys.swallow(k.code);
    } else if !keys.holds(k.code) {
        // Down since before the console opened: the game's again once it
        // closes, and it types nothing.
        keys.wait(k.code);
        return true;
    }
    let Some(console) = ui.console() else {
        return true;
    };
    if toggles || k.code == KeyCode::Escape {
        if !k.repeat {
            console.close();
        }
        return true;
    }
    match k.code {
        KeyCode::Enter | KeyCode::NumpadEnter => console.key(UiKey::Enter),
        KeyCode::Backspace => console.key(UiKey::Backspace),
        KeyCode::Delete => console.key(UiKey::Delete),
        KeyCode::ArrowLeft => console.key(UiKey::Left),
        KeyCode::ArrowRight => console.key(UiKey::Right),
        KeyCode::PageUp => console.key(UiKey::PageUp),
        KeyCode::PageDown => console.key(UiKey::PageDown),
        KeyCode::ArrowUp => console.previous(),
        KeyCode::ArrowDown => console.next(),
        _ => {
            if let Some(c) = k.text.filter(|c| !c.is_control()) {
                console.text_input(c);
            }
        }
    }
    true
}

impl<A: AudioOut> Session<A> {
    /// [`console_key`] over the session's menus.
    pub(super) fn console_key(&mut self, k: Key) -> bool {
        self.ui
            .as_mut()
            .is_some_and(|ui| console_key(ui, self.binds.map(), &mut self.keys, k))
    }

    pub fn console_is_open(&self) -> bool {
        self.ui.as_ref().is_some_and(UiLayer::console_open)
    }

    /// Runs what was entered.
    pub(super) fn update_console(&mut self) {
        let Some(console) = self.ui.as_mut().and_then(UiLayer::console) else {
            return;
        };
        for line in console.take_lines() {
            self.note(|_| format!("console {line}"));
            let reply = self.console_run(&line).unwrap_or_else(|refused| refused);
            eprintln!("console: {line}\n{reply}");
            if let Some(console) = self.ui.as_mut().and_then(UiLayer::console) {
                console.print(&reply);
            }
        }
    }
}

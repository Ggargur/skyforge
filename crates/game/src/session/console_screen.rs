//! The console in the game ([`sky_ui::console_menu`]): its keys, the
//! lines it gives to the command layer ([`Session::console`]) and the
//! click that picks a reference, as `prid` does.
//!
//! The console key is the control map's `Console` (a place on the
//! keyboard, not a character) and Escape closes too (UESP
//! "Skyrim:Console"). Open, it has every key: what it types comes from the
//! keyboard's layout, the rest does nothing, and none reaches the game or
//! the menu under it. The world stands still (UESP, same page: it pauses
//! scenes and dialogue).

use glam::Vec3;
use sky_ui::{UiKey, UiLayer};
use winit::keyboard::KeyCode;

use super::{Key, Session};
use crate::audio::AudioOut;
use crate::controls::{ControlMap, Device, GAMEPLAY, scan_code};
use crate::sink::SceneSink;
use crate::ui::KeyRouter;

/// How far a click picks, in units: whatever is drawn under it.
/// TODO(unverified): the original's reach, and whether it also picks what
/// cannot be activated (statics), which this does not.
const CLICK_REACH: f32 = 100_000.0;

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

    pub(crate) fn console_is_open(&self) -> bool {
        self.ui.as_ref().is_some_and(UiLayer::console_open)
    }

    /// Runs what was entered, and keeps the line of the picked reference.
    pub(super) fn update_console(&mut self) {
        let Some(console) = self.ui.as_mut().and_then(UiLayer::console) else {
            return;
        };
        if !console.is_up() {
            return;
        }
        for line in console.take_lines() {
            let reply = self.console(&line);
            eprintln!("console: {line}\n{reply}");
            if let Some(console) = self.ui.as_mut().and_then(UiLayer::console) {
                console.print(&reply);
            }
        }
        let picked = self.play.console_selected;
        let text = picked.map(|r| self.describe(r)).unwrap_or_default();
        if let Some(console) = self.ui.as_mut().and_then(UiLayer::console) {
            console.set_selection(&text);
        }
    }

    /// A click at window pixels picks the reference drawn there. A click
    /// on nothing keeps the pick.
    pub(super) fn console_click(&mut self, (x, y): (f64, f64), scene: &dyn SceneSink) {
        let (Some(ui), Some(scripts)) = (self.ui.as_ref(), self.scripts.as_ref()) else {
            return;
        };
        let (w, h) = ui.size();
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let camera = self.view_camera();
        let inverse = camera.view_projection(w / h).inverse();
        let at = Vec3::new(2.0 * x as f32 / w - 1.0, 1.0 - 2.0 * y as f32 / h, 1.0);
        // Depth is reversed: 1 is the near plane, a half is beyond it.
        let dir = (inverse.project_point3(Vec3::new(at.x, at.y, 0.5))
            - inverse.project_point3(at))
        .normalize_or_zero();
        if !dir.is_finite() || dir == Vec3::ZERO {
            return;
        }
        let found = scripts.host.pick_reaching(
            CLICK_REACH,
            camera.position,
            dir,
            scene,
            &self.rig.world,
        );
        if let Some((r, _)) = found {
            self.play.console_selected = Some(r);
        }
    }
}

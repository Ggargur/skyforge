//! The HUD (`interface/hudmenu.swf`) driven by game state.
//!
//! The movie's functions live on `_root.HUDMovieBaseInstance`. Their names
//! and arguments are the ones mods call through SKSE's `UI.Invoke` and
//! hook (SkyUI's minimap hooks `SetCompassAngle`; many Papyrus mods call
//! `SetHealthMeterPercent`), as listed in public HUD write-ups:
//!
//! - `InitExtensions()`: the game calls it once the menu is loaded.
//! - `SetHealthMeterPercent(percent 0..100, force)`, and `Magicka`, `Stamina`.
//! - `SetCompassAngle(playerAngle, compassAngle, showCompass)`: degrees,
//!   0 north, 90 east.
//! - `SetCrosshairTarget(activate, name, showButton, textOnly, favorMode,
//!   showCrosshair, weight, cost, fieldValue, fieldText)`.
//! - `SetCrosshairEnabled(flag)`, `ShowMessage(text)` (notifications).

use crate::menu::{Menu, Value};

const ROOT: &str = "_root.HUDMovieBaseInstance";

/// What the crosshair is on.
#[derive(Debug, Clone, PartialEq)]
pub struct CrosshairTarget {
    /// The activate prompt, e.g. `Open Whiterun`.
    pub text: String,
}

/// The game state the HUD shows.
#[derive(Debug, Clone, PartialEq)]
pub struct HudState {
    /// Player health, magicka and stamina as fractions of their maximum.
    pub health: f32,
    pub magicka: f32,
    pub stamina: f32,
    /// The camera's heading in degrees: 0 north (+Y), 90 east (+X).
    pub heading: f32,
    pub crosshair: Option<CrosshairTarget>,
}

impl Default for HudState {
    fn default() -> HudState {
        HudState {
            health: 1.0,
            magicka: 1.0,
            stamina: 1.0,
            heading: 0.0,
            crosshair: None,
        }
    }
}

/// Heading (0 north, clockwise) of a camera facing `(cos yaw, sin yaw)`.
pub fn heading_from_yaw(yaw: f32) -> f32 {
    (90.0 - yaw.to_degrees()).rem_euclid(360.0)
}

/// Meter percent as the movie takes it: the fraction clamped to 0..1 and
/// times 100, rounded to a tenth so tiny changes are not resent.
fn percent(f: f32) -> f64 {
    (f64::from(f.clamp(0.0, 1.0)) * 1000.0).round() / 10.0
}

/// The HUD menu and what was last sent to it.
pub struct Hud {
    menu: Menu,
    sent: Option<HudState>,
}

impl Hud {
    /// Starts the HUD on a loaded `hudmenu.swf`.
    pub fn new(mut menu: Menu) -> Hud {
        menu.invoke(&format!("{ROOT}.InitExtensions"), &[]);
        // The base mode on the movie's mode stack: every part shows.
        menu.invoke(
            &format!("{ROOT}.ShowElements"),
            &[Value::String("All".into()), true.into()],
        );
        menu.invoke(&format!("{ROOT}.SetCrosshairEnabled"), &[true.into()]);
        Hud { menu, sent: None }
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

    /// Sends what changed since the last update.
    pub fn update(&mut self, s: &HudState) {
        let old = self.sent.take();
        let first = old.is_none();
        let changed = |f: fn(&HudState) -> f64| old.as_ref().is_none_or(|o| f(o) != f(s));
        for (function, value) in [
            (
                "SetHealthMeterPercent",
                changed(|s| percent(s.health)).then(|| percent(s.health)),
            ),
            (
                "SetMagickaMeterPercent",
                changed(|s| percent(s.magicka)).then(|| percent(s.magicka)),
            ),
            (
                "SetStaminaMeterPercent",
                changed(|s| percent(s.stamina)).then(|| percent(s.stamina)),
            ),
        ] {
            if let Some(p) = value {
                // Unforced, the movie animates the bar to the value and
                // fades the meter in; a full meter at the start is set
                // forced, so it stays hidden as in the game.
                let force = first && p >= 100.0;
                self.call(function, &[p.into(), force.into()]);
            }
        }
        let heading = f64::from(s.heading.rem_euclid(360.0));
        if old
            .as_ref()
            .is_none_or(|o| (f64::from(o.heading.rem_euclid(360.0)) - heading).abs() > 0.01)
        {
            self.call(
                "SetCompassAngle",
                &[heading.into(), heading.into(), true.into()],
            );
        }
        if old.as_ref().is_none_or(|o| o.crosshair != s.crosshair) {
            let args: Vec<Value> = match &s.crosshair {
                Some(t) => vec![
                    true.into(),
                    Value::String(t.text.clone()),
                    true.into(),
                    false.into(),
                    false.into(),
                    true.into(),
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                ],
                None => vec![
                    false.into(),
                    Value::String(String::new()),
                    false.into(),
                    false.into(),
                    false.into(),
                    true.into(),
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                ],
            };
            self.call("SetCrosshairTarget", &args);
        }
        self.sent = Some(s.clone());
    }

    /// A `Debug.Notification` line (top left, fades out on its own).
    pub fn notify(&mut self, text: &str) {
        self.call("ShowMessage", &[Value::String(text.to_string())]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_is_clockwise_from_north() {
        use std::f32::consts::FRAC_PI_2;
        assert!((heading_from_yaw(FRAC_PI_2) - 0.0).abs() < 1e-3); // +Y
        assert!((heading_from_yaw(0.0) - 90.0).abs() < 1e-3); // +X east
        assert!((heading_from_yaw(-FRAC_PI_2) - 180.0).abs() < 1e-3);
        assert!((heading_from_yaw(std::f32::consts::PI) - 270.0).abs() < 1e-3);
    }

    #[test]
    fn percents_are_clamped_and_rounded() {
        assert_eq!(percent(0.75), 75.0);
        assert_eq!(percent(1.5), 100.0);
        assert_eq!(percent(-1.0), 0.0);
        assert_eq!(percent(0.12345), 12.3);
    }
}

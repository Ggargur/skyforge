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
//! - `ShowElements(mode, show)`: pushes (or pops) a mode on the movie's
//!   mode stack. Each of its parts (`HudElements`) has a flag per mode it
//!   shows in, read from the movie: in `InventoryMode` only the
//!   notifications (`MessagesBlock`) and quest updates show.

use std::time::Duration;

use crate::menu::{Menu, Value};

const ROOT: &str = "_root.HUDMovieBaseInstance";
/// `QuestNotification.SKILL_LEVEL_UPDATE`.
const SKILL_LEVEL_UPDATE: f64 = 1.0;

/// How long the movie's opening animation runs.
const STARTUP: Duration = Duration::from_millis(2500);

/// What the crosshair is on.
#[derive(Debug, Clone, PartialEq)]
pub struct CrosshairTarget {
    /// The activate prompt, e.g. `Open Whiterun`.
    pub text: String,
    /// What it is on belongs to someone else: the prompt is red.
    pub owned: bool,
}

/// The red of an owned object's prompt.
/// TODO(unverified): the game's own shade.
const OWNED_COLOR: &str = "#FF0000";

impl CrosshairTarget {
    /// The name as the movie takes it (`htmlText`): the prompt, red when
    /// owned (and escaped then, since it is markup).
    fn markup(&self) -> String {
        if !self.owned {
            return self.text.clone();
        }
        let mut out = format!("<font color='{OWNED_COLOR}'>");
        for c in self.text.chars() {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                c => out.push(c),
            }
        }
        out.push_str("</font>");
        out
    }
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

/// The `force` arguments of the `Set*MeterPercent` calls that take a
/// meter from `before` (none at the start) to `now`, in order.
///
/// Seen through the bridge: unforced, the movie's meter takes the value
/// as its target and fades in (only when the target moves), but its bar
/// only follows while filling up; forced, the bar jumps straight to the
/// value without showing the meter. So a fall is sent unforced (the
/// meter shows) and then forced (the bar drops at once), a rise only
/// unforced (the bar fills), and a full meter at the start only forced
/// (it stays hidden, as in the game).
fn meter_calls(before: Option<f64>, now: f64) -> &'static [bool] {
    match before {
        Some(b) if b == now => &[],
        Some(b) if now > b => &[false],
        None if now >= 100.0 => &[true],
        _ => &[false, true],
    }
}

/// The HUD menu and what was last sent to it.
pub struct Hud {
    menu: Menu,
    sent: Option<HudState>,
    /// The mode pushed over "All", if any.
    mode: Option<&'static str>,
    /// The subtitle up now ([`Hud::subtitle`]).
    subtitle: Option<String>,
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
        // TODO(unverified): the game's `bGeneralSubtitles` setting; the
        // lines actors say in the world are always subtitled here.
        menu.invoke(&format!("{ROOT}.SetSubtitlesEnabled"), &[true.into()]);
        // The movie opens with a short animation by the compass (a gold
        // emblem for about two seconds). The game loads the HUD behind
        // its main menu, so the player never sees it: run it out here.
        let frame = Duration::from_secs_f64(1.0 / menu.frame_rate().max(1.0));
        let frames = (STARTUP.as_secs_f64() / frame.as_secs_f64()).ceil() as usize;
        for _ in 0..frames {
            menu.advance(frame);
        }
        Hud {
            menu,
            sent: None,
            mode: None,
            subtitle: None,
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

    /// Sends what changed since the last update.
    pub fn update(&mut self, s: &HudState) {
        let old = self.sent.take();
        let meters = [
            (
                "SetHealthMeterPercent",
                s.health,
                old.as_ref().map(|o| o.health),
            ),
            (
                "SetMagickaMeterPercent",
                s.magicka,
                old.as_ref().map(|o| o.magicka),
            ),
            (
                "SetStaminaMeterPercent",
                s.stamina,
                old.as_ref().map(|o| o.stamina),
            ),
        ];
        for (function, now, before) in meters {
            let p = percent(now);
            let before = before.map(percent);
            for force in meter_calls(before, p) {
                self.call(function, &[p.into(), (*force).into()]);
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
                    Value::String(t.markup()),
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

    /// The mode the HUD shows in over the base "All" (`None`: every
    /// part), e.g. `InventoryMode` under a menu that shows only the
    /// notifications. Changes only when it differs.
    pub fn set_mode(&mut self, mode: Option<&'static str>) {
        if self.mode == mode {
            return;
        }
        if let Some(old) = self.mode.take() {
            self.call("ShowElements", &[Value::String(old.into()), false.into()]);
        }
        if let Some(new) = mode {
            self.call("ShowElements", &[Value::String(new.into()), true.into()]);
        }
        self.mode = mode;
    }

    /// The mode set with [`Hud::set_mode`].
    pub fn mode(&self) -> Option<&'static str> {
        self.mode
    }

    /// The subtitle of a line said in the world (`ShowSubtitle` of the
    /// movie, at the bottom of the screen); `None` hides it. Only a change
    /// is sent.
    pub fn subtitle(&mut self, text: Option<&str>) {
        if self.subtitle.as_deref() == text {
            return;
        }
        match text {
            Some(t) => self.call("ShowSubtitle", &[Value::String(t.to_string())]),
            None => self.call("HideSubtitle", &[]),
        };
        self.subtitle = text.map(str::to_owned);
    }

    /// A `Debug.Notification` line (top left, fades out on its own).
    pub fn notify(&mut self, text: &str) {
        self.call("ShowMessage", &[Value::String(text.to_string())]);
    }

    /// The "Skill increased" notification at the top of the screen, as
    /// the game shows it: `QuestUpdateBaseInstance.ShowNotification` with
    /// the skill-level type (1), the player's `level` and the level
    /// meter moving from `start` to `end` (fractions of the level; past 1
    /// the movie shows "Level up" and the next level, and plays its
    /// sound).
    pub fn skill_increased(&mut self, text: &str, level: u16, start: f32, end: f32) {
        let n = |v: f32| Value::Number(if v.is_finite() { f64::from(v) } else { 0.0 });
        self.call(
            "QuestUpdateBaseInstance.ShowNotification",
            &[
                Value::String(text.to_string()),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::Number(0.0),
                Value::Number(SKILL_LEVEL_UPDATE),
                Value::Number(f64::from(level)),
                n(start),
                n(end),
                Value::String(String::new()),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owned_prompt_is_red_markup_and_a_free_one_is_the_plain_text() {
        let free = CrosshairTarget {
            text: "Take Sword & <Shield>".into(),
            owned: false,
        };
        assert_eq!(free.markup(), "Take Sword & <Shield>");
        let owned = CrosshairTarget {
            text: "Steal Sword & <Shield>".into(),
            owned: true,
        };
        assert_eq!(
            owned.markup(),
            "<font color='#FF0000'>Steal Sword &amp; &lt;Shield&gt;</font>"
        );
    }

    #[test]
    fn heading_is_clockwise_from_north() {
        use std::f32::consts::FRAC_PI_2;
        assert!((heading_from_yaw(FRAC_PI_2) - 0.0).abs() < 1e-3); // +Y
        assert!((heading_from_yaw(0.0) - 90.0).abs() < 1e-3); // +X east
        assert!((heading_from_yaw(-FRAC_PI_2) - 180.0).abs() < 1e-3);
        assert!((heading_from_yaw(std::f32::consts::PI) - 270.0).abs() < 1e-3);
    }

    #[test]
    fn meters_drop_forced_and_fill_unforced() {
        assert_eq!(meter_calls(None, 100.0), [true]);
        assert_eq!(meter_calls(None, 40.0), [false, true]);
        assert_eq!(meter_calls(Some(100.0), 20.0), [false, true]);
        assert_eq!(meter_calls(Some(20.0), 50.0), [false]);
        assert_eq!(meter_calls(Some(50.0), 50.0), [] as [bool; 0]);
    }

    #[test]
    fn percents_are_clamped_and_rounded() {
        assert_eq!(percent(0.75), 75.0);
        assert_eq!(percent(1.5), 100.0);
        assert_eq!(percent(-1.0), 0.0);
        assert_eq!(percent(0.12345), 12.3);
    }
}

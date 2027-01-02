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
//! - `CompassTargetDataA`, then `SetCompassMarkers()`: the markers on the
//!   compass, four numbers each: bearing in degrees (as the heading),
//!   alpha 0..100, the marker clip's frame and its scale in percent. The
//!   movie places them by the next `SetCompassAngle`. Seen in the running
//!   movie: the array and the two methods are among its members, as are
//!   the constants `CompassMarkerLocations` (5) and
//!   `CompassMarkerUndiscovered` (72); what each number does was found by
//!   setting it and reading the clips it made back. Frame `4 + type` is a
//!   discovered location's icon and `71 + type` its outline (every frame
//!   drawn and looked at; 1 and 2 are quest markers, [`QUEST_FRAME`] and
//!   [`QUEST_DOOR_FRAME`], and 3 the player's own, [`PLAYER_SET_FRAME`]).
//! - `SetCrosshairTarget(activate, name, showButton, textOnly, favorMode,
//!   showCrosshair, weight, cost, fieldValue, fieldText)`.
//! - `SetCrosshairEnabled(flag)`, `ShowMessage(text)` (notifications).
//! - `QuestUpdateBaseInstance`: the quest updates at the top of the screen
//!   (read from its ActionScript). `ShowNotification(text, status, sound,
//!   objectives, type, level, start, end, dragon text)` types `status: text`
//!   in capitals (type 0, quests), then slides in the objective lines of
//!   the array `ObjectivesA` (a text and a status each, three at a time).
//!   It asks the engine for the sounds (`PlaySound`: the one given, and
//!   the objectives' own). `CanShowNotification()` is false until its
//!   letters are done: the next one waits for it.
//! - `ShowTutorialHintText(text, show)`: the help message, in the movie's
//!   own place (read from its ActionScript; an `[event]` in the text would
//!   ask the engine for button art, so the game puts key names instead).
//! - `ShowElements(mode, show)`: pushes (or pops) a mode on the movie's
//!   mode stack. Each of its parts (`HudElements`) has a flag per mode it
//!   shows in, read from the movie: in `InventoryMode` only the
//!   notifications (`MessagesBlock`) and quest updates show, in
//!   `DialogueMode` those and the compass, and in neither, nor in
//!   `BarterMode`, `BookMode`, `TweenMode` or `WorldMapMode`, the subtitle
//!   (`SubtitleTextHolder`; seen in the running movie).
//!   The game also asks for `CartMode` (`Game.SetHudCartMode`) and
//!   `MovementDisabled` (the movement controls taken), both mode names the
//!   movie has.
//! - The sneaking player's eye is the movie's `StealthMeterInstance`, the
//!   engine's to drive (the movie hands it over with the text's clips in
//!   `RegisterComponents`). Seen in the running movie: `StealthMode` shows
//!   every part but the crosshair; the instance's frames are labeled
//!   `FadeIn`, `FadeOut` and `FadedOut`; `SneakAnimInstance`'s 120 frames
//!   go from a flat line (1) to a slightly open eye (from about 25), a
//!   half-open one (about 60) and an open one (from about 90; frame 100
//!   is labeled `visible`), and `SneakTextHolder` played from `Start` flashes the
//!   text of `SneakTextClip.SneakTextInstance` and fades it by itself.
//! - `ShowSurvivalElements(show, {aTemperatureLevel, aColdPenaltyPercent,
//!   aHungerPenaltyPercent, aExhaustionPenaltyPercent}, force)`: Survival
//!   Mode's parts. A penalty is drawn at the end of the health, stamina or
//!   magicka bar, and the meters' percents are then of what is left of the
//!   bar.
//!
//! # Sources
//!
//! `interface/hudmenu.swf` of the game's data: public HUD write-ups,
//! the running movie and, for the modes of its parts, Survival Mode's and
//! the parts of the sneaking eye, its compiled ActionScript. It was compared with this module (docs/clean-room.md,
//! "The interface movies"); nothing of the movie's code is here.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::item_menu::{num, obj};
use crate::menu::{Menu, Value};

const ROOT: &str = "_root.HUDMovieBaseInstance";
/// `QuestNotification.SKILL_LEVEL_UPDATE`.
const SKILL_LEVEL_UPDATE: f64 = 1.0;

/// How long the movie's opening animation runs.
const STARTUP: Duration = Duration::from_millis(2500);

/// Announcements waiting for the movie at most; the oldest go first.
pub const MAX_WAITING: usize = 32;

/// A quest's news ([`Hud::announce`]): a banner (`status: title`), its
/// objectives, or both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestUpdate {
    /// The quest's name; empty for objectives alone.
    pub title: String,
    pub status: String,
    /// The banner's sound, by its descriptor's editor id; empty for none.
    pub sound: &'static str,
    /// Each objective's text and status (empty for a new one).
    pub objectives: Vec<(String, String)>,
}

/// What waits for the quest updates' clip.
enum Waiting {
    Quest(QuestUpdate),
    /// The arguments of a `ShowNotification` without objectives.
    Line(Vec<Value>),
}

/// What the crosshair is on.
#[derive(Debug, Clone, PartialEq)]
pub struct CrosshairTarget {
    /// The activate prompt, e.g. `Open Whiterun`.
    pub text: String,
}

/// The last map marker type (`TNAM`) the movie has an icon for
/// (Dragonborn's Castle Karstaag).
pub const MARKER_TYPES: u8 = 59;

/// The compass frames of a quest target and of the door on the way to one
/// (the marker clip's `Quest` and `QuestDoor`).
pub const QUEST_FRAME: u16 = 1;
pub const QUEST_DOOR_FRAME: u16 = 2;
/// The compass frame of the player's own marker (`PlayerSet`).
pub const PLAYER_SET_FRAME: u16 = 3;

/// The compass frame of a marker of `kind` (`TNAM`): its icon when
/// `found`, else its outline; None for a type without one.
pub fn marker_frame(kind: u8, found: bool) -> Option<u16> {
    let kind = (1..=MARKER_TYPES)
        .contains(&kind)
        .then_some(u16::from(kind))?;
    Some(if found { 4 + kind } else { 71 + kind })
}

/// A marker on the compass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompassMarker {
    /// Degrees, 0 north, clockwise.
    pub bearing: f32,
    /// 0 (gone) to 1.
    pub alpha: f32,
    /// The marker clip's frame ([`marker_frame`]).
    pub frame: u16,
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
    /// The compass's markers, later ones drawn over earlier.
    pub markers: Vec<CompassMarker>,
    /// The movie's mode the game wants (`ShowElements`): `CartMode`,
    /// `MovementDisabled`, or none.
    pub mode: Option<&'static str>,
    /// The view is not from the player's eye (a killmove's camera): no
    /// crosshair, and nothing named by it. TODO(unverified): no public
    /// source says what the original's HUD shows then; `hudmenu.swf` has
    /// no mode for it, so the rest stays.
    pub filmed: bool,
    /// Survival Mode's parts, while it runs.
    pub survival: Option<SurvivalHud>,
    /// The eye in the crosshair's place, while the player sneaks.
    pub stealth: Option<StealthHud>,
}

/// What a sneaking player is told.
#[derive(Debug, Clone, PartialEq)]
pub struct StealthHud {
    /// 0 (nobody notices) to 1 (detected).
    pub meter: f32,
    /// Whether anyone has detected the player.
    pub detected: bool,
    /// The word flashed when `detected` changes (`sSneakDetected` or
    /// `sSneakHidden`).
    pub text: Arc<str>,
}

/// The frame of `SneakAnimInstance` that is the open eye.
const EYE_OPEN: f32 = 100.0;

/// The eye's frame for `s`: from the flat line at a meter of 0 to the open
/// eye at 1 or once detected.
///
/// TODO(unverified): that the original spreads its meter evenly over the
/// frames; what its frames past 100 are for is not known either.
fn eye_frame(s: &StealthHud) -> u16 {
    let meter = if s.detected { 1.0 } else { s.meter };
    // NaN casts to 0, and the frame is 1.
    1 + (meter.clamp(0.0, 1.0) * (EYE_OPEN - 1.0)).round() as u16
}

/// What the movie's Survival Mode parts show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurvivalHud {
    /// The temperature meter's state: 0 neutral, 1 by a fire, 2 warm,
    /// 3 cold, 4 freezing, as the movie names its frames.
    pub temperature: u8,
    /// Percent of the health, stamina and magicka bars the needs take.
    pub cold: f32,
    pub hunger: f32,
    pub exhaustion: f32,
}

impl Default for HudState {
    fn default() -> HudState {
        HudState {
            health: 1.0,
            magicka: 1.0,
            stamina: 1.0,
            heading: 0.0,
            crosshair: None,
            markers: Vec::new(),
            mode: None,
            filmed: false,
            survival: None,
            stealth: None,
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

/// `CompassTargetDataA` for `markers`, rounded so that standing still
/// resends nothing.
fn marker_data(markers: &[CompassMarker]) -> Vec<f64> {
    markers
        .iter()
        .filter(|m| m.bearing.is_finite() && m.alpha.is_finite())
        .flat_map(|m| {
            [
                (f64::from(m.bearing.rem_euclid(360.0)) * 10.0).round() / 10.0,
                (f64::from(m.alpha.clamp(0.0, 1.0)) * 100.0).round(),
                f64::from(m.frame),
                100.0,
            ]
        })
        .collect()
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
    /// While `StealthMode` is pushed, under `mode`: the eye's frame and
    /// whether the player was detected, as last sent.
    stealth: Option<(u16, bool)>,
    /// The subtitle up now ([`Hud::subtitle`]).
    subtitle: Option<String>,
    /// The crosshair and opacity last set ([`Hud::settings`]).
    shown: (bool, f32),
    /// The last help message, kept to fade out with.
    hint: String,
    /// The Survival Mode parts as last sent; None while hidden. Kept apart
    /// from `sent`, so that the parts of a mode gone are always taken down.
    survival: Option<SurvivalHud>,
    /// The announcements not yet shown, in order.
    waiting: VecDeque<Waiting>,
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
        // On for good: a line the settings turn off is not sent.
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
            stealth: None,
            subtitle: None,
            shown: (true, 1.0),
            hint: String::new(),
            survival: None,
            waiting: VecDeque::new(),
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
        let markers = marker_data(&s.markers);
        let new_markers = old
            .as_ref()
            .map_or(!markers.is_empty(), |o| marker_data(&o.markers) != markers);
        if new_markers {
            let data = markers.iter().map(|&v| Value::Number(v)).collect();
            self.menu
                .set(&format!("{ROOT}.CompassTargetDataA"), Value::List(data));
            self.call("SetCompassMarkers", &[]);
        }
        let heading = f64::from(s.heading.rem_euclid(360.0));
        // The angle places the markers, so it follows new ones too.
        if new_markers
            || old
                .as_ref()
                .is_none_or(|o| (f64::from(o.heading.rem_euclid(360.0)) - heading).abs() > 0.01)
        {
            self.call(
                "SetCompassAngle",
                &[heading.into(), heading.into(), true.into()],
            );
        }
        if old
            .as_ref()
            .is_none_or(|o| o.crosshair != s.crosshair || o.filmed != s.filmed)
        {
            let shown = Value::from(!s.filmed);
            let args: Vec<Value> = match s.crosshair.as_ref().filter(|_| !s.filmed) {
                Some(t) => vec![
                    true.into(),
                    Value::String(t.text.clone()),
                    true.into(),
                    false.into(),
                    false.into(),
                    shown.clone(),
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
                    shown.clone(),
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                    Value::Undefined,
                ],
            };
            self.call("SetCrosshairTarget", &args);
        }
        if s.survival != self.survival {
            self.show_survival(s.survival);
        }
        self.show_stealth(s.stealth.as_ref());
        self.sent = Some(s.clone());
    }

    /// The sneaking player's eye: `StealthMode` pushed (below the mode of
    /// [`Hud::set_mode`], which has the last word) and faded in on
    /// crouching, faded out and popped on rising; the word flashes when
    /// `detected` changes during a crouch.
    fn show_stealth(&mut self, now: Option<&StealthHud>) {
        let was = self.stealth;
        self.stealth = now.map(|s| (eye_frame(s), s.detected));
        let meter = "StealthMeterInstance";
        if was.is_some() != now.is_some() {
            let over = self.mode;
            self.set_mode(None);
            let shown = now.is_some();
            let mode = Value::String("StealthMode".into());
            self.call("ShowElements", &[mode, shown.into()]);
            self.set_mode(over);
            let fade = if shown { "FadeIn" } else { "FadeOut" };
            self.call(
                &format!("{meter}.gotoAndPlay"),
                &[Value::String(fade.into())],
            );
        }
        let Some(s) = now else { return };
        let frame = eye_frame(s);
        if was.map(|w| w.0) != Some(frame) {
            let frame = Value::Number(frame.into());
            self.call(&format!("{meter}.SneakAnimInstance.gotoAndStop"), &[frame]);
        }
        if was.is_some_and(|w| w.1 != s.detected) {
            let text =
                format!("{ROOT}.{meter}.SneakTextHolder.SneakTextClip.SneakTextInstance.text");
            self.menu.set(&text, Value::String(s.text.to_string()));
            let start = Value::String("Start".into());
            self.call(&format!("{meter}.SneakTextHolder.gotoAndPlay"), &[start]);
        }
    }

    /// `ShowSurvivalElements(show, data, force)` of `hudmenu.swf`: the
    /// cold's share of the health bar, the hunger's of the stamina bar,
    /// the exhaustion's of the magicka bar (the meters' percents are of
    /// what is left), and the temperature by the compass. Forced, as when
    /// they first show, they are there at once; else they move.
    fn show_survival(&mut self, now: Option<SurvivalHud>) {
        let force = self.survival.is_none();
        self.survival = now;
        let data = now.map(|v| {
            obj(vec![
                ("aTemperatureLevel", num(v.temperature)),
                ("aColdPenaltyPercent", Value::Number(v.cold.into())),
                ("aHungerPenaltyPercent", Value::Number(v.hunger.into())),
                (
                    "aExhaustionPenaltyPercent",
                    Value::Number(v.exhaustion.into()),
                ),
            ])
        });
        let args = [
            data.is_some().into(),
            data.unwrap_or(Value::Undefined),
            force.into(),
        ];
        self.call("ShowSurvivalElements", &args);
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

    /// Whether the crosshair shows and how opaque the HUD is (0 to 1).
    pub fn settings(&mut self, crosshair: bool, opacity: f32) {
        let opacity = if opacity.is_finite() {
            opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if self.shown.0 != crosshair {
            self.call("SetCrosshairEnabled", &[crosshair.into()]);
        }
        if self.shown.1 != opacity {
            let alpha = Value::Number(f64::from(opacity) * 100.0);
            self.menu.set(&format!("{ROOT}._alpha"), alpha);
        }
        self.shown = (crosshair, opacity);
    }

    /// The subtitle [`Hud::subtitle`] last asked the movie for.
    pub fn shown_subtitle(&self) -> Option<&str> {
        self.subtitle.as_deref()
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

    /// A help message (`ShowTutorialHintText`: the hint's text, and
    /// whether it fades in or out); `None` fades the last one out.
    pub fn help(&mut self, text: Option<&str>) {
        if let Some(t) = text {
            self.hint = t.to_owned();
        }
        let args = [Value::String(self.hint.clone()), text.is_some().into()];
        self.call("ShowTutorialHintText", &args);
    }

    /// A `Debug.Notification` line (top left, fades out on its own).
    pub fn notify(&mut self, text: &str) {
        self.call("ShowMessage", &[Value::String(text.to_string())]);
    }

    /// The notification of a map marker found, at the top of the screen:
    /// `line` through the quest updates' method, as the skill
    /// notification, with the plain type 0, no status and no level meter.
    /// Queued as [`Hud::announce`] does.
    ///
    /// TODO(unverified): that the game shows a discovery this way.
    pub fn discovered(&mut self, line: &str) {
        self.queue(Waiting::Line(notification(line, "", "", 0, 0.0, 0.0)));
    }

    /// The "Skill increased" notification at the top of the screen, as
    /// the game shows it: `QuestUpdateBaseInstance.ShowNotification` with
    /// the skill-level type (1), the player's `level` and the level
    /// meter moving from `start` to `end` (fractions of the level; past 1
    /// the movie shows "Level up" and the next level, and plays its
    /// sound). Queued as [`Hud::announce`] does.
    pub fn skill_increased(&mut self, text: &str, level: u16, start: f32, end: f32) {
        let n = |v: f32| if v.is_finite() { f64::from(v) } else { 0.0 };
        let mut args = notification(text, "", "", 0, n(start), n(end));
        args[4] = Value::Number(SKILL_LEVEL_UPDATE);
        args[5] = Value::Number(f64::from(level));
        self.queue(Waiting::Line(args));
    }

    /// Queues a quest's news; [`Hud::pump`] shows it in its turn.
    pub fn announce(&mut self, update: QuestUpdate) {
        self.queue(Waiting::Quest(update));
    }

    fn queue(&mut self, what: Waiting) {
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back(what);
    }

    /// Announcements not yet given to the movie.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Gives the movie the next announcement, if it is free to show one.
    /// Not to be called while the HUD is not drawn: it would pass unseen.
    pub fn pump(&mut self) {
        // A movie without the method (a mod's) takes what comes.
        if self.waiting.is_empty()
            || self.call("QuestUpdateBaseInstance.CanShowNotification", &[]) == Value::Bool(false)
        {
            return;
        }
        let args = match self.waiting.pop_front() {
            Some(Waiting::Quest(q)) => {
                let lines = q
                    .objectives
                    .iter()
                    .flat_map(|(text, status)| [text, status])
                    .map(|t| Value::String(t.clone()))
                    .collect();
                self.set_objective_lines(lines);
                let count = q.objectives.len();
                notification(&q.title, &q.status, q.sound, count, 0.0, 0.0)
            }
            Some(Waiting::Line(args)) => args,
            None => return,
        };
        self.call("QuestUpdateBaseInstance.ShowNotification", &args);
    }

    fn set_objective_lines(&mut self, lines: Vec<Value>) {
        let path = format!("{ROOT}.QuestUpdateBaseInstance.ObjectivesA");
        self.menu.set(&path, Value::List(lines));
    }

    /// Drops what waits, and the objective lines still to slide in: a load
    /// announces nothing of the game left.
    pub fn clear_announcements(&mut self) {
        self.waiting.clear();
        self.set_objective_lines(Vec::new());
        self.menu.take_calls();
    }

    /// The sounds the movie asked for since the last take, by their
    /// descriptors' editor ids.
    pub fn take_sounds(&mut self) -> Vec<String> {
        self.menu
            .take_calls()
            .into_iter()
            .filter(|c| c.name == "PlaySound")
            // Its `GameDelegate` numbers each call ahead of the name.
            .filter_map(|c| {
                c.args.into_iter().find_map(|a| match a {
                    Value::String(name) => Some(name),
                    _ => None,
                })
            })
            .collect()
    }
}

/// The arguments of `ShowNotification` for a plain line or a quest's
/// banner (type 0).
fn notification(
    text: &str,
    status: &str,
    sound: &str,
    objectives: usize,
    start: f64,
    end: f64,
) -> Vec<Value> {
    vec![
        Value::String(text.to_string()),
        Value::String(status.to_string()),
        Value::String(sound.to_string()),
        Value::Number(objectives as f64),
        Value::Number(0.0),
        Value::Number(0.0),
        Value::Number(start),
        Value::Number(end),
        Value::String(String::new()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_frames_follow_the_type_and_whether_it_is_found() {
        assert_eq!(marker_frame(1, true), Some(5));
        assert_eq!(marker_frame(1, false), Some(72));
        assert_eq!(marker_frame(59, false), Some(130));
        assert_eq!(marker_frame(0, true), None);
        assert_eq!(marker_frame(60, true), None);
    }

    #[test]
    fn marker_data_is_four_numbers_each_and_skips_what_is_not_finite() {
        let m = |bearing, alpha| CompassMarker {
            bearing,
            alpha,
            frame: 7,
        };
        let data = marker_data(&[m(-30.0, 0.5), m(f32::NAN, 1.0), m(725.04, 2.0)]);
        assert_eq!(data, [330.0, 50.0, 7.0, 100.0, 5.0, 100.0, 7.0, 100.0]);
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

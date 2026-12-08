//! Which weather shows and how it changes: the current weather, the one
//! fading out, how far the transition is, and when the next change is due.
//! Pure state: the host ticks it with the time passed and the weathers the
//! place allows, scripts steer it through the Papyrus `Weather` natives,
//! and a save stores it whole.
//!
//! What is documented (UESP `CLMT`/`REGN`/`WTHR`, the CK wiki's `Weather`
//! script): a climate and a region list weathers with a chance each, a
//! region's list replaces the climate's, a weather has a "transition
//! delta", `SetActive` fades to a weather and `ForceActive` shows it at
//! once, an override holds a weather until `ReleaseOverride`, and the
//! `fWeatherTransAccel` setting (16 in `Skyrim.esm`) belongs to the
//! accelerated `SetActive`. What is not, and is this project's
//! reconstruction, marked UNVERIFIED:
//!
//! * A transition advances by `transition delta / `[`TRANS_DELTA_PER_SECOND`]
//!   per real second: 32 seconds for the vanilla delta of 125 (xEdit shows
//!   the stored byte divided by 4), `fWeatherTransAccel` times faster when
//!   accelerated; a delta of 0 changes at once. UNVERIFIED (scale, and
//!   that it runs on real time).
//! * The fade is linear in that progress. UNVERIFIED.
//! * A new weather is rolled [`CHANGE_HOURS_MIN`] to [`CHANGE_HOURS_MAX`]
//!   game hours after the last change, and at once when the place stops
//!   allowing the current one (another region, another worldspace).
//!   UNVERIFIED (the period; `CLMT` volatility is not used).
//! * The `GLOB` of a list entry is ignored (no vanilla entry has one).

use sky_loadorder::GlobalFormId;

use crate::sky::{Pick, pick_weather};
use crate::weather::ClimateWeather;

/// Transition progress per real second is the weather's transition delta
/// divided by this. UNVERIFIED.
pub const TRANS_DELTA_PER_SECOND: f32 = 4000.0;
/// `fWeatherTransAccel` in `Skyrim.esm`.
pub const DEFAULT_TRANS_ACCEL: f32 = 16.0;
/// Game hours between automatic weather changes. UNVERIFIED.
pub const CHANGE_HOURS_MIN: f32 = 3.0;
pub const CHANGE_HOURS_MAX: f32 = 8.0;

/// The weather of the sky. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeatherState {
    pub current: Option<GlobalFormId>,
    /// The weather fading out, during a transition.
    pub outgoing: Option<GlobalFormId>,
    /// How far `current` has faded in: 0 at the start of a transition, 1
    /// when there is none.
    pub transition: f32,
    /// The running transition is an accelerated one.
    pub accelerated: bool,
    /// A script holds the weather: nothing is rolled until released.
    pub overridden: bool,
    /// Game hours until the next roll.
    pub hours_to_change: f32,
    /// State of the generator the rolls draw from.
    pub rng: u64,
}

impl Default for WeatherState {
    fn default() -> Self {
        WeatherState {
            current: None,
            outgoing: None,
            transition: 1.0,
            accelerated: false,
            overridden: false,
            hours_to_change: 0.0,
            rng: 0x2545_F491_4F6C_DD1D,
        }
    }
}

/// What a weather list allows: its entries with a positive chance.
fn allows(choices: &[ClimateWeather], weather: GlobalFormId) -> bool {
    choices.iter().any(|c| c.weather == weather && c.chance > 0)
}

impl WeatherState {
    /// xorshift64*: the next 32 random bits.
    fn next_u32(&mut self) -> u32 {
        let mut x = self.rng.max(1);
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    fn schedule(&mut self) {
        let u = self.next_u32() as f32 / u32::MAX as f32;
        self.hours_to_change = CHANGE_HOURS_MIN + u * (CHANGE_HOURS_MAX - CHANGE_HOURS_MIN);
    }

    /// Whether a weather is fading out.
    pub fn in_transition(&self) -> bool {
        self.outgoing.is_some()
    }

    /// `Weather.SetActive`: fades to `weather`. With `overridden` it stays
    /// until [`release_override`](Self::release_override). Asking for the
    /// current weather only changes the override.
    pub fn set_active(&mut self, weather: GlobalFormId, overridden: bool, accelerate: bool) {
        self.overridden = overridden;
        if self.current == Some(weather) {
            return;
        }
        match self.current {
            Some(old) => {
                // Mid-fade, the weather showing most stays as the one
                // fading out (a third weather cannot be blended).
                if self.outgoing.is_none() || self.transition >= 0.5 {
                    self.outgoing = Some(old);
                }
                self.transition = 0.0;
                self.accelerated = accelerate;
            }
            None => {
                self.outgoing = None;
                self.transition = 1.0;
                self.accelerated = false;
            }
        }
        self.current = Some(weather);
        self.schedule();
    }

    /// `Weather.ForceActive`: shows `weather` at once.
    pub fn force_active(&mut self, weather: GlobalFormId, overridden: bool) {
        self.overridden = overridden;
        self.current = Some(weather);
        self.outgoing = None;
        self.transition = 1.0;
        self.accelerated = false;
        self.schedule();
    }

    /// `Weather.ReleaseOverride`: the place picks the weather again.
    pub fn release_override(&mut self) {
        self.overridden = false;
    }

    /// Picks a weather from `choices` by chance; `None` when none has one.
    pub fn roll(&mut self, choices: &[ClimateWeather]) -> Option<GlobalFormId> {
        let picks: Vec<Pick> = choices.iter().map(|c| Pick { chance: c.chance }).collect();
        let roll = self.next_u32();
        pick_weather(&picks, roll).map(|i| choices[i].weather)
    }

    /// Arriving somewhere (a worldspace, a loaded save without a weather):
    /// unless a script holds the weather, one the place does not allow is
    /// replaced at once, without a fade.
    pub fn settle(&mut self, choices: &[ClimateWeather]) {
        if self.overridden || choices.is_empty() {
            return;
        }
        if self.current.is_none_or(|w| !allows(choices, w))
            && let Some(w) = self.roll(choices)
        {
            self.force_active(w, false);
        }
    }

    /// Advances a running transition by `real_seconds`; `trans_delta` is
    /// the current weather's and `accel` the `fWeatherTransAccel` setting.
    pub fn advance_transition(&mut self, real_seconds: f32, trans_delta: u8, accel: f32) {
        if self.outgoing.is_none() {
            return;
        }
        let mut rate = f32::from(trans_delta) / TRANS_DELTA_PER_SECOND;
        if self.accelerated {
            rate *= accel.max(1.0);
        }
        if trans_delta == 0 {
            self.transition = 1.0;
        } else {
            self.transition += rate * real_seconds.max(0.0);
        }
        if self.transition >= 1.0 {
            self.transition = 1.0;
            self.outgoing = None;
            self.accelerated = false;
        }
    }

    /// Lets `game_hours` pass toward the next change and rolls a weather
    /// from `choices` when one is due, or when the camera `arrived` in a
    /// place (its weather list changed) that does not allow the current
    /// one. A weather a script set without an override so holds until the
    /// next change is due or the place changes (CK wiki: the override only
    /// decides whether the place may replace it). Nothing happens under an
    /// override or during a transition. Returns whether the weather
    /// changed.
    pub fn advance_change(
        &mut self,
        game_hours: f32,
        choices: &[ClimateWeather],
        arrived: bool,
    ) -> bool {
        if self.overridden || self.in_transition() || choices.is_empty() {
            return false;
        }
        self.hours_to_change -= game_hours.max(0.0);
        let allowed = self.current.is_some_and(|w| allows(choices, w));
        let due = self.hours_to_change <= 0.0 || self.current.is_none();
        if !due && (allowed || !arrived) {
            return false;
        }
        let Some(next) = self.roll(choices) else {
            return false;
        };
        let before = self.current;
        if before == Some(next) {
            self.schedule();
            return false;
        }
        self.set_active(next, false, false);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: GlobalFormId = GlobalFormId(1);
    const B: GlobalFormId = GlobalFormId(2);
    const C: GlobalFormId = GlobalFormId(3);

    fn list(entries: &[(GlobalFormId, i32)]) -> Vec<ClimateWeather> {
        entries
            .iter()
            .map(|&(weather, chance)| ClimateWeather {
                weather,
                chance,
                global: GlobalFormId::NULL,
            })
            .collect()
    }

    #[test]
    fn set_active_fades_and_force_active_does_not() {
        let mut s = WeatherState::default();
        s.set_active(A, false, false);
        assert_eq!((s.current, s.outgoing, s.transition), (Some(A), None, 1.0));
        s.set_active(B, false, false);
        assert_eq!(
            (s.current, s.outgoing, s.transition),
            (Some(B), Some(A), 0.0)
        );
        assert!(s.in_transition());
        s.force_active(C, true);
        assert_eq!((s.current, s.outgoing, s.transition), (Some(C), None, 1.0));
        assert!(s.overridden);
        // The current weather again: only the override changes.
        s.set_active(C, false, false);
        assert!(!s.overridden && !s.in_transition());
    }

    #[test]
    fn a_transition_takes_32_seconds_at_the_vanilla_delta() {
        let mut s = WeatherState::default();
        s.force_active(A, false);
        s.set_active(B, false, false);
        s.advance_transition(16.0, 125, DEFAULT_TRANS_ACCEL);
        assert!((s.transition - 0.5).abs() < 1e-6);
        assert_eq!(s.outgoing, Some(A));
        s.advance_transition(16.1, 125, DEFAULT_TRANS_ACCEL);
        assert_eq!((s.transition, s.outgoing), (1.0, None));
        // Nothing to advance without a transition.
        s.advance_transition(100.0, 125, DEFAULT_TRANS_ACCEL);
        assert_eq!(s.transition, 1.0);
    }

    #[test]
    fn accelerated_and_zero_delta_transitions() {
        let mut s = WeatherState::default();
        s.force_active(A, false);
        s.set_active(B, false, true);
        s.advance_transition(1.0, 125, DEFAULT_TRANS_ACCEL);
        assert!((s.transition - 0.5).abs() < 1e-6, "16 times faster");
        s.advance_transition(1.1, 125, DEFAULT_TRANS_ACCEL);
        assert!(!s.in_transition() && !s.accelerated);
        s.set_active(A, false, false);
        s.advance_transition(0.0, 0, DEFAULT_TRANS_ACCEL);
        assert!(!s.in_transition(), "delta 0 changes at once");
    }

    #[test]
    fn rolls_follow_the_chances() {
        let mut s = WeatherState::default();
        let choices = list(&[(A, 70), (B, 30), (C, 0)]);
        let mut counts = [0; 3];
        for _ in 0..10_000 {
            match s.roll(&choices) {
                Some(A) => counts[0] += 1,
                Some(B) => counts[1] += 1,
                _ => counts[2] += 1,
            }
        }
        assert_eq!(counts[2], 0, "a weather without a chance is never picked");
        assert!((6700..7300).contains(&counts[0]), "{counts:?}");
        assert_eq!(s.roll(&list(&[(A, 0)])), None);
        assert_eq!(s.roll(&[]), None);
    }

    #[test]
    fn the_weather_changes_when_due() {
        let mut s = WeatherState::default();
        let choices = list(&[(A, 50), (B, 50)]);
        s.settle(&choices);
        let first = s.current.expect("settled");
        assert!(!s.in_transition(), "settling does not fade");
        assert!((CHANGE_HOURS_MIN..=CHANGE_HOURS_MAX).contains(&s.hours_to_change));
        assert!(
            !s.advance_change(CHANGE_HOURS_MIN - 0.1, &choices, false),
            "not due yet"
        );
        // Over enough periods the other weather comes up, with a fade.
        let mut changed = false;
        for _ in 0..64 {
            if s.advance_change(CHANGE_HOURS_MAX, &choices, false) {
                changed = true;
                break;
            }
        }
        assert!(changed);
        assert_eq!(s.outgoing, Some(first));
        assert_ne!(s.current, Some(first));
        // Nothing is rolled while the fade runs.
        let now = s.current;
        assert!(!s.advance_change(100.0, &choices, true));
        assert_eq!(s.current, now);
    }

    #[test]
    fn a_place_that_does_not_allow_the_weather_replaces_it() {
        let mut s = WeatherState::default();
        s.force_active(A, false);
        // Walking into a region: a fade, at once.
        assert!(s.advance_change(0.0, &list(&[(B, 100)]), true));
        assert_eq!((s.current, s.outgoing), (Some(B), Some(A)));
        // Arriving in a worldspace: no fade.
        let mut s = WeatherState::default();
        s.force_active(A, false);
        s.settle(&list(&[(C, 100)]));
        assert_eq!((s.current, s.outgoing), (Some(C), None));
        // An allowed weather stays.
        s.settle(&list(&[(C, 1), (B, 99)]));
        assert_eq!(s.current, Some(C));
    }

    #[test]
    fn an_override_holds_the_weather_until_released() {
        let mut s = WeatherState::default();
        s.force_active(A, true);
        let choices = list(&[(B, 100)]);
        assert!(!s.advance_change(1000.0, &choices, true));
        s.settle(&choices);
        assert_eq!(s.current, Some(A));
        s.release_override();
        assert!(s.advance_change(0.0, &choices, true));
        assert_eq!(s.current, Some(B));
    }

    #[test]
    fn a_scripted_weather_without_override_holds_until_the_next_change() {
        let choices = list(&[(A, 100)]);
        // SetActive: B fades in and stays once the fade ends.
        let mut s = WeatherState::default();
        s.settle(&choices);
        s.set_active(B, false, false);
        s.advance_transition(40.0, 125, 16.0);
        assert!(!s.in_transition());
        for _ in 0..100 {
            assert!(!s.advance_change(0.01, &choices, false));
        }
        assert_eq!((s.current, s.outgoing), (Some(B), None));
        // ForceActive: the same, from the next frame on.
        let mut s = WeatherState::default();
        s.settle(&choices);
        s.force_active(C, false);
        assert!(!s.advance_change(0.01, &choices, false));
        assert_eq!(s.current, Some(C));
        // The normal change timer takes it back to the place's weather.
        assert!(s.advance_change(CHANGE_HOURS_MAX, &choices, false));
        assert_eq!((s.current, s.outgoing), (Some(A), Some(C)));
        // So does walking into another place, since nothing holds it.
        let mut s = WeatherState::default();
        s.force_active(C, false);
        assert!(s.advance_change(0.0, &choices, true));
        assert_eq!(s.current, Some(A));
    }

    #[test]
    fn set_active_mid_fade_keeps_the_weather_showing_most() {
        // Early in the fade the old weather still shows: it stays outgoing.
        let mut s = WeatherState::default();
        s.force_active(A, false);
        s.set_active(B, false, false);
        s.transition = 0.2;
        s.set_active(C, false, false);
        assert_eq!(
            (s.current, s.outgoing, s.transition),
            (Some(C), Some(A), 0.0)
        );
        // Late in the fade the new one does.
        let mut s = WeatherState::default();
        s.force_active(A, false);
        s.set_active(B, false, false);
        s.transition = 0.8;
        s.set_active(C, false, false);
        assert_eq!(
            (s.current, s.outgoing, s.transition),
            (Some(C), Some(B), 0.0)
        );
    }

    #[test]
    fn the_same_state_rolls_the_same_weathers() {
        let choices = list(&[(A, 1), (B, 1), (C, 1)]);
        let run = |mut s: WeatherState| -> Vec<Option<GlobalFormId>> {
            (0..20).map(|_| s.roll(&choices)).collect()
        };
        assert_eq!(run(WeatherState::default()), run(WeatherState::default()));
    }
}

//! The rules of sleeping and waiting ([`crate::session`] carries them
//! out): what refuses it, what the HUD then says and the date and time
//! the menu shows.
//!
//! The refusals and their messages are the load order's `sNoSleep...` and
//! `sNoWait...` game settings (read from the data). UESP ("Skyrim:
//! Sleeping", "Skyrim:Waiting") lists the same cases. TODO(unverified):
//! the order they are checked in, how near an enemy must be
//! ([`ENEMY_RADIUS`]), and the pace the hours pass at ([`HOUR_SECONDS`]).
//! Not used: `sNoSleepInCell`/`sNoWaitInCell` and
//! `sNoSleepWarnToLeave`/`sNoWaitWarnToLeave` (what raises them is not
//! known).

use sky_world::World;

use crate::calendar::StartDate;
use crate::names::Names;

/// How near an enemy refuses sleeping and waiting (units).
pub const ENEMY_RADIUS: f32 = 4096.0;

/// Real seconds each hour takes while the menu counts.
pub const HOUR_SECONDS: f32 = 0.4;

/// Why the game refuses to let the player sleep or wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    InAir,
    TakingDamage,
    EnemiesNear,
    /// A guard is making an arrest.
    Alarm,
    Trespassing,
}

/// What is true of the player right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dangers {
    pub in_air: bool,
    pub taking_damage: bool,
    pub enemies_near: bool,
    pub alarm: bool,
    pub trespassing: bool,
}

impl Dangers {
    /// The first thing that refuses, if any.
    pub fn refusal(self) -> Option<Refusal> {
        [
            (self.in_air, Refusal::InAir),
            (self.taking_damage, Refusal::TakingDamage),
            (self.enemies_near, Refusal::EnemiesNear),
            (self.alarm, Refusal::Alarm),
            (self.trespassing, Refusal::Trespassing),
        ]
        .into_iter()
        .find_map(|(on, r)| on.then_some(r))
    }
}

impl Refusal {
    /// The game setting with its message, and the English to use when the
    /// load order has none.
    pub fn setting(self, sleeping: bool) -> (&'static str, &'static str) {
        match (self, sleeping) {
            (Refusal::InAir, true) => ("sNoSleepInAir", "You cannot sleep while in the air."),
            (Refusal::InAir, false) => ("sNoWaitInAir", "You cannot wait while in the air."),
            (Refusal::TakingDamage, true) => (
                "sNoSleepTakingHealthDamage",
                "You cannot sleep while taking health damage.",
            ),
            (Refusal::TakingDamage, false) => (
                "sNoWaitTakingHealthDamage",
                "You cannot wait while taking health damage.",
            ),
            (Refusal::EnemiesNear, true) => (
                "sNoSleepHostileActorsNear",
                "You cannot sleep when enemies are nearby.",
            ),
            (Refusal::EnemiesNear, false) => (
                "sNoWaitHostileActorsNear",
                "You cannot wait when enemies are nearby.",
            ),
            (Refusal::Alarm, true) => (
                "sNoSleepWhileAlarm",
                "You cannot sleep while you are being arrested.",
            ),
            (Refusal::Alarm, false) => (
                "sNoWaitWhileAlarm",
                "You cannot wait while you are being arrested.",
            ),
            (Refusal::Trespassing, true) => {
                ("sNoSleepTrespass", "You cannot sleep while trespassing.")
            }
            (Refusal::Trespassing, false) => {
                ("sNoWaitTrespass", "You cannot wait while trespassing.")
            }
        }
    }

    /// The message of the load order.
    pub fn text(self, sleeping: bool, world: &World<'_>, names: Option<&Names>) -> String {
        let (setting, english) = self.setting(sleeping);
        names
            .and_then(|n| n.setting_texts(world, &[setting]).pop())
            .flatten()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| english.to_owned())
    }
}

/// The time and date over the menu's slider, `days` game days after the
/// start and `hour` o'clock. TODO(unverified): the original's layout.
pub fn time_text(date: StartDate, days: f64, hour: f32) -> String {
    let minutes = if hour.is_finite() {
        (hour.rem_euclid(24.0) * 60.0).floor() as u32 % (24 * 60)
    } else {
        0
    };
    let (h, m) = (minutes / 60, minutes % 60);
    let half = if h < 12 { "AM" } else { "PM" };
    let twelve = match h % 12 {
        0 => 12,
        other => other,
    };
    format!("{twelve}:{m:02} {half}, {}", date.date_text(days))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_danger_refuses_with_its_own_setting() {
        assert_eq!(Dangers::default().refusal(), None);
        let all = Dangers {
            in_air: true,
            taking_damage: true,
            enemies_near: true,
            alarm: true,
            trespassing: true,
        };
        assert_eq!(all.refusal(), Some(Refusal::InAir));
        let only = |f: fn(&mut Dangers)| {
            let mut d = Dangers::default();
            f(&mut d);
            d.refusal()
        };
        assert_eq!(only(|d| d.taking_damage = true), Some(Refusal::TakingDamage));
        assert_eq!(only(|d| d.enemies_near = true), Some(Refusal::EnemiesNear));
        assert_eq!(only(|d| d.alarm = true), Some(Refusal::Alarm));
        assert_eq!(only(|d| d.trespassing = true), Some(Refusal::Trespassing));
        for r in [
            Refusal::InAir,
            Refusal::TakingDamage,
            Refusal::EnemiesNear,
            Refusal::Alarm,
            Refusal::Trespassing,
        ] {
            assert!(r.setting(true).0.starts_with("sNoSleep"));
            assert!(r.setting(false).0.starts_with("sNoWait"));
        }
    }

    #[test]
    fn the_menu_shows_the_time_and_date() {
        let start = StartDate::default();
        assert_eq!(
            time_text(start, 0.3, 8.0),
            "8:00 AM, Morndas, 17 Last Seed, 4E 201"
        );
        assert_eq!(
            time_text(start, 1.0, 0.5),
            "12:30 AM, Tirdas, 18 Last Seed, 4E 201"
        );
        assert!(time_text(start, 0.0, 13.0).starts_with("1:00 PM"));
        assert!(time_text(start, 0.0, f32::NAN).starts_with("12:00 AM"));
    }
}

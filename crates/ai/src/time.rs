//! Game time as packages see it, and package schedules (`PSDT`).
//!
//! The calendar is the Tamrielic one (UESP "Lore:Calendar"): twelve months
//! of 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31 days and a seven-day
//! week from Sundas (0) to Loredas (6). The game starts on the 17th of Last
//! Seed (month 7), 4E 201, which UESP gives as a Sundas
//! (TODO(unverified): the weekday of the start date).
//!
//! # Schedule rules
//!
//! A package runs when every set field matches: the month (-1 any; 12..15
//! the seasons spring, summer, autumn and winter, as xEdit names them),
//! the day of the week (-1 any; 7 Morndas to Fredas, 8 Sundas and Loredas,
//! 9 Morndas/Middas/Fredas, 10 Tirdas/Turdas), the date (0 any), and the
//! time: from `hour:minute` for `duration` minutes, wrapping past
//! midnight. Unverified choices:
//!
//! - an hour of -1, or a duration of 0 or less, means any time of day
//!   (vanilla has "24x8" sleep packages stored with hour -1 and duration
//!   0, which only make sense as "always");
//! - a season is three months, the way the Tamrielic months follow the
//!   Gregorian ones: spring First Seed to Second Seed, summer Midyear to
//!   Last Seed, autumn Heartfire to Sun's Dusk, winter Evening Star to
//!   Sun's Dawn;
//! - a window that wraps past midnight is matched against the day, date
//!   and month it started on, so a Loredas 22:00 window still runs at
//!   02:00 on Sundas.

use sky_loadorder::GlobalFormId;
use sky_records::package::PackageSchedule;

use crate::rng::Rng;

/// Days in each month.
pub const MONTH_DAYS: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// The start of a new game: 17th of Last Seed, a Sundas.
pub const START_MONTH: u32 = 7;
pub const START_DATE: u32 = 17;
pub const START_WEEKDAY: u32 = 0;

/// A moment of game time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GameTime {
    /// 0 Morning Star ..= 11 Evening Star.
    pub month: u32,
    /// Day of the month, from 1.
    pub date: u32,
    /// 0 Sundas ..= 6 Loredas.
    pub weekday: u32,
    /// Hour of the day, `0.0..24.0`.
    pub hour: f32,
}

impl GameTime {
    /// The moment `days` (fractional) after midnight of the start date.
    pub fn from_days_since_start(days: f64) -> GameTime {
        let days = days.max(0.0);
        let whole = days.floor() as u64;
        let hour = ((days - days.floor()) * 24.0) as f32;
        let weekday = ((u64::from(START_WEEKDAY) + whole) % 7) as u32;
        let (mut month, mut date) = (START_MONTH, START_DATE);
        let mut left = whole;
        // Walk month by month (at most a year of iterations per call
        // modulo whole years).
        left %= 365;
        while left > 0 {
            let in_month = MONTH_DAYS[month as usize];
            let to_end = u64::from(in_month - date) + 1;
            if left >= to_end {
                left -= to_end;
                month = (month + 1) % 12;
                date = 1;
            } else {
                date += left as u32;
                left = 0;
            }
        }
        GameTime {
            month,
            date,
            weekday,
            hour,
        }
    }

    /// The same hour of the day before (the calendar wraps a year).
    pub fn previous_day(&self) -> GameTime {
        let weekday = (self.weekday + 6) % 7;
        let (month, date) = if self.date > 1 {
            (self.month, self.date - 1)
        } else {
            let m = (self.month + 11) % 12;
            (m, MONTH_DAYS[m as usize % 12])
        };
        GameTime {
            month,
            date,
            weekday,
            hour: self.hour,
        }
    }

    /// Minutes since midnight.
    pub fn minute_of_day(&self) -> f32 {
        self.hour * 60.0
    }
}

/// When a sandbox that lets sleep has its actor sleep: the start of the
/// night is drawn between the two `start` hours (the game settings
/// `iSandboxSleepStartMin` and `Max`; a second before the first is past
/// midnight) and lasts between the two `duration` hours
/// (`iSandboxSleepDurationMin` and `Max`). The values are the CK wiki's
/// defaults ("Sandbox (Procedure)"); the masters set none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SleepHours {
    pub start: (f32, f32),
    pub duration: (f32, f32),
}

impl Default for SleepHours {
    fn default() -> Self {
        SleepHours {
            start: (19.0, 1.0),
            duration: (6.0, 10.0),
        }
    }
}

impl SleepHours {
    /// Whether `actor` is in its night at `time`. Each actor draws once a
    /// night, from who it is and the date its evening has: nothing is
    /// kept, and a load in the night draws the same.
    ///
    /// TODO(unverified): the original's draw (its distribution, whether
    /// hours are whole, what a load does).
    pub fn asleep(&self, actor: GlobalFormId, time: &GameTime) -> bool {
        // A night begun yesterday may run into today.
        [(*time, 0.0), (time.previous_day(), 24.0)]
            .iter()
            .any(|(evening, add)| {
                let (start, length) = self.night(actor, evening);
                (0.0..length).contains(&(time.hour + add - start))
            })
    }

    /// The hour the night of `evening`'s date starts (past 24: after its
    /// midnight) and how long it lasts.
    pub fn night(&self, actor: GlobalFormId, evening: &GameTime) -> (f32, f32) {
        let hour = |v: f32, or: f32| if (0.0..=24.0).contains(&v) { v } else { or };
        let d = SleepHours::default();
        let first = hour(self.start.0, d.start.0);
        let mut last = hour(self.start.1, d.start.1);
        if last < first {
            last += 24.0;
        }
        let short = hour(self.duration.0, d.duration.0);
        let long = hour(self.duration.1, d.duration.1).max(short);
        let date = u64::from(evening.month * 32 + evening.date);
        let mut rng = Rng::new(actor.0.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ date);
        (rng.range(first, last), rng.range(short, long))
    }
}

/// The months (0..12) of a `PSDT` season, 12..=15 (see the module docs).
fn season_months(season: i8) -> Option<[u32; 3]> {
    match season {
        12 => Some([2, 3, 4]),
        13 => Some([5, 6, 7]),
        14 => Some([8, 9, 10]),
        15 => Some([11, 0, 1]),
        _ => None,
    }
}

/// Whether a schedule allows its package at `t` (see the module docs).
pub fn schedule_allows(s: &PackageSchedule, t: &GameTime) -> bool {
    // The time window first: it decides which day the other fields see.
    let mut day = *t;
    if s.hour >= 0 && s.duration > 0 && s.duration < 24 * 60 {
        let start = f32::from(s.hour) * 60.0 + f32::from(s.minute.max(0));
        let now = t.minute_of_day();
        let since = (now - start).rem_euclid(24.0 * 60.0);
        if since >= s.duration as f32 {
            return false;
        }
        if now < start {
            // Past midnight: the window began the day before.
            day = t.previous_day();
        }
    }
    let month_ok = match s.month {
        m if m < 0 => true,
        m @ 0..=11 => m as u32 == day.month,
        m => season_months(m).is_none_or(|ms| ms.contains(&day.month)),
    };
    if !month_ok {
        return false;
    }
    let day_ok = match s.day_of_week {
        d if d < 0 => true,
        d @ 0..=6 => d as u32 == day.weekday,
        7 => (1..=5).contains(&day.weekday),
        8 => day.weekday == 0 || day.weekday == 6,
        9 => matches!(day.weekday, 1 | 3 | 5),
        10 => matches!(day.weekday, 2 | 4),
        _ => true,
    };
    day_ok && (s.date == 0 || u32::from(s.date) == day.date)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched(hour: i8, duration: i32) -> PackageSchedule {
        PackageSchedule {
            month: -1,
            day_of_week: -1,
            date: 0,
            hour,
            minute: -1,
            unused: [0; 3],
            duration,
        }
    }

    fn at(hour: f32) -> GameTime {
        GameTime {
            month: 7,
            date: 17,
            weekday: 0,
            hour,
        }
    }

    /// CK wiki "Sandbox (Procedure)": bed from between 19:00 and 1:00,
    /// for 6 to 10 hours.
    #[test]
    fn a_night_starts_in_the_evening_and_lasts_hours() {
        let s = SleepHours::default();
        for actor in 1..500_u64 {
            let actor = GlobalFormId(actor);
            let (start, length) = s.night(actor, &at(20.0));
            assert!((19.0..=25.0).contains(&start), "{start}");
            assert!((6.0..=10.0).contains(&length), "{length}");
            assert!(!s.asleep(actor, &at(12.0)), "noon");
            assert!(!s.asleep(actor, &at(18.9)), "evening");
            // From 1:00 to 1:00 + 6 h minus the latest start: everyone.
            let next = GameTime {
                date: 18,
                ..at(1.01)
            };
            assert!(s.asleep(actor, &next), "{start} {length}");
            // The same night on both sides of midnight and of a load.
            let before = GameTime {
                date: 17,
                ..at((start + 0.1).min(23.99))
            };
            if start < 23.8 {
                assert!(s.asleep(actor, &before));
            }
            let woken = start + length - 24.0;
            let mut t = GameTime {
                date: 18,
                ..at(woken - 0.05)
            };
            assert!(s.asleep(actor, &t));
            t.hour = woken + 0.05;
            assert!(!s.asleep(actor, &t));
        }
    }

    #[test]
    fn nonsense_hours_are_the_defaults() {
        let bad = SleepHours {
            start: (f32::NAN, 1e30),
            duration: (-1.0, f32::INFINITY),
        };
        let actor = GlobalFormId(5);
        assert_eq!(
            bad.night(actor, &at(20.0)),
            SleepHours::default().night(actor, &at(20.0))
        );
        let none = SleepHours {
            start: (0.0, 0.0),
            duration: (0.0, 0.0),
        };
        assert!(!none.asleep(actor, &at(0.0)));
    }

    #[test]
    fn calendar_advances_through_months_and_weeks() {
        let t = GameTime::from_days_since_start(0.5);
        assert_eq!((t.month, t.date, t.weekday), (7, 17, 0));
        assert!((t.hour - 12.0).abs() < 1e-3);
        // Last Seed has 31 days: 15 days on is the 1st of Heartfire.
        let t = GameTime::from_days_since_start(15.0);
        assert_eq!((t.month, t.date, t.weekday), (8, 1, 1));
        let t = GameTime::from_days_since_start(365.0 + 2.25);
        assert_eq!((t.month, t.date), (7, 19));
        assert_eq!(t.weekday, (367 % 7) as u32);
        assert!((t.hour - 6.0).abs() < 1e-3);
    }

    #[test]
    fn time_windows_wrap_midnight() {
        let night = sched(22, 8 * 60);
        assert!(schedule_allows(&night, &at(22.0)));
        assert!(schedule_allows(&night, &at(23.5)));
        assert!(schedule_allows(&night, &at(3.0)));
        assert!(!schedule_allows(&night, &at(6.0)), "ends at 06:00");
        assert!(!schedule_allows(&night, &at(12.0)));
        let day = sched(8, 12 * 60);
        assert!(schedule_allows(&day, &at(8.0)) && schedule_allows(&day, &at(19.9)));
        assert!(!schedule_allows(&day, &at(20.0)) && !schedule_allows(&day, &at(7.9)));
        let minute = PackageSchedule {
            minute: 30,
            ..sched(8, 30)
        };
        assert!(!schedule_allows(&minute, &at(8.25)));
        assert!(schedule_allows(&minute, &at(8.75)));
    }

    #[test]
    fn any_time_and_whole_day() {
        assert!(schedule_allows(&sched(-1, 0), &at(3.0)));
        assert!(schedule_allows(&sched(5, 0), &at(3.0)));
        assert!(schedule_allows(&sched(5, 24 * 60), &at(4.99)));
    }

    #[test]
    fn days_dates_and_months_filter() {
        let mut s = sched(-1, 0);
        s.day_of_week = 7; // weekdays
        let mut t = at(10.0);
        t.weekday = 0;
        assert!(!schedule_allows(&s, &t));
        t.weekday = 3;
        assert!(schedule_allows(&s, &t));
        s.day_of_week = 10;
        assert!(!schedule_allows(&s, &t));
        t.weekday = 4;
        assert!(schedule_allows(&s, &t));
        let mut s = sched(-1, 0);
        s.date = 17;
        assert!(schedule_allows(&s, &at(1.0)));
        s.date = 18;
        assert!(!schedule_allows(&s, &at(1.0)));
        let mut s = sched(-1, 0);
        s.month = 8;
        assert!(!schedule_allows(&s, &at(1.0)));
    }

    #[test]
    fn seasons_cover_three_months_each() {
        let mut s = sched(-1, 0);
        // Last Seed (7) is summer.
        s.month = 13;
        assert!(schedule_allows(&s, &at(1.0)));
        for season in [12, 14, 15] {
            s.month = season;
            assert!(!schedule_allows(&s, &at(1.0)), "season {season}");
        }
        s.month = 15;
        let mut t = at(1.0);
        t.month = 0;
        assert!(schedule_allows(&s, &t), "Morning Star is winter");
        s.month = 16;
        assert!(schedule_allows(&s, &t), "unknown values do not filter");
    }

    #[test]
    fn a_window_past_midnight_belongs_to_the_day_it_started() {
        // Loredas (6) from 22:00 for 8 hours.
        let mut s = sched(22, 8 * 60);
        s.day_of_week = 6;
        let mut t = at(23.0);
        t.weekday = 6;
        assert!(schedule_allows(&s, &t));
        // 02:00 on Sundas is still Loredas night.
        t.weekday = 0;
        t.hour = 2.0;
        assert!(schedule_allows(&s, &t));
        // But not 02:00 on Loredas, which is Fredas night.
        t.weekday = 6;
        assert!(!schedule_allows(&s, &t));
        // The date and the month roll back across a month's start.
        let mut s = sched(22, 8 * 60);
        s.date = 31;
        s.month = 6;
        let t = GameTime {
            month: 7,
            date: 1,
            weekday: 3,
            hour: 1.0,
        };
        assert!(schedule_allows(&s, &t));
        let back = GameTime {
            month: 0,
            date: 1,
            weekday: 0,
            hour: 1.0,
        }
        .previous_day();
        assert_eq!((back.month, back.date, back.weekday), (11, 31, 6));
    }
}

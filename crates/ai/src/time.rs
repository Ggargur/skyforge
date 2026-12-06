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
//! A package runs when every set field matches: the month (-1 any), the
//! day of the week (-1 any; 7 Morndas to Fredas, 8 Sundas and Loredas,
//! 9 Morndas/Middas/Fredas, 10 Tirdas/Turdas), the date (0 any), and the
//! time: from `hour:minute` for `duration` minutes, wrapping past
//! midnight. Unverified choices:
//!
//! - an hour of -1, or a duration of 0 or less, means any time of day
//!   (vanilla has "24x8" sleep packages stored with hour -1 and duration
//!   0, which only make sense as "always");
//! - the day, date and month are those of the current moment, also for a
//!   window that started the evening before.

use sky_records::package::PackageSchedule;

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

    /// Minutes since midnight.
    pub fn minute_of_day(&self) -> f32 {
        self.hour * 60.0
    }
}

/// Whether a schedule allows its package at `t` (see the module docs).
pub fn schedule_allows(s: &PackageSchedule, t: &GameTime) -> bool {
    if s.month >= 0 && s.month as u32 != t.month {
        return false;
    }
    let day_ok = match s.day_of_week {
        d if d < 0 => true,
        d @ 0..=6 => d as u32 == t.weekday,
        7 => (1..=5).contains(&t.weekday),
        8 => t.weekday == 0 || t.weekday == 6,
        9 => matches!(t.weekday, 1 | 3 | 5),
        10 => matches!(t.weekday, 2 | 4),
        _ => true,
    };
    if !day_ok {
        return false;
    }
    if s.date != 0 && u32::from(s.date) != t.date {
        return false;
    }
    if s.hour < 0 || s.duration <= 0 {
        return true;
    }
    let start = f32::from(s.hour) * 60.0 + f32::from(s.minute.max(0));
    let now = t.minute_of_day();
    let since = (now - start).rem_euclid(24.0 * 60.0);
    // A duration of a whole day or more covers every minute.
    since < s.duration as f32 || s.duration >= 24 * 60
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

    #[test]
    fn calendar_advances_through_months_and_weeks() {
        let t = GameTime::from_days_since_start(0.5);
        assert_eq!((t.month, t.date, t.weekday), (7, 17, 0));
        assert!((t.hour - 12.0).abs() < 1e-3);
        // Last Seed has 31 days: 15 days on is the 1st of Hearthfire.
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
}

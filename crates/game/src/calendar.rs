//! The date the tween menu shows ("Morndas, 17 Last Seed, 4E 201").
//!
//! The game counts days from its start (`GameDaysPassed`); the calendar is
//! the one of Tamriel: twelve months of the usual lengths and seven days
//! of the week. The start is the load order's `GameDay`, `GameMonth` and
//! `GameYear` ([`StartDate`]). `TODO(unverified)`: the weekday the start
//! falls on (Morndas) and the order of the text come from memory of the
//! game, not from a public source read here.

/// The months, from the first of the year.
const MONTHS: [(&str, u32); 12] = [
    ("Morning Star", 31),
    ("Sun's Dawn", 28),
    ("First Seed", 31),
    ("Rain's Hand", 30),
    ("Second Seed", 31),
    ("Midyear", 30),
    ("Sun's Height", 31),
    ("Last Seed", 31),
    ("Hearthfire", 30),
    ("Frostfall", 31),
    ("Sun's Dusk", 30),
    ("Evening Star", 31),
];

/// The days of the week.
const WEEKDAYS: [&str; 7] = [
    "Sundas", "Morndas", "Tirdas", "Middas", "Turdas", "Fredas", "Loredas",
];

/// Days in a year.
const YEAR: u32 = 365;
/// The weekday the start falls on (index into [`WEEKDAYS`]): Morndas.
const START_WEEKDAY: u32 = 1;

/// The day the game starts on, from the globals `GameDay` (the day of the
/// month, from 1), `GameMonth` (from 0) and `GameYear` (4E); the 17th of
/// Last Seed, 4E 201 where the load order does not set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartDate {
    /// The day of the year, from 0.
    day_of_year: u32,
    year: u32,
}

impl Default for StartDate {
    fn default() -> Self {
        StartDate::new(17.0, 7.0, 201.0)
    }
}

impl StartDate {
    /// The date of day `day` (from 1) of month `month` (from 0) in year
    /// `year`; a value out of range, or not a number, is held to the
    /// calendar.
    pub fn new(day: f32, month: f32, year: f32) -> StartDate {
        let whole = |v: f32| if v.is_finite() { v.max(0.0) as u32 } else { 0 };
        let month = (whole(month) as usize).min(MONTHS.len() - 1);
        let before: u32 = MONTHS[..month].iter().map(|m| m.1).sum();
        let day = whole(day).clamp(1, MONTHS[month].1);
        StartDate {
            day_of_year: before + day - 1,
            year: whole(year).min(u32::MAX / 2),
        }
    }

    /// The start the load order sets (see the type's docs).
    pub fn from_world(world: &sky_world::World<'_>) -> StartDate {
        let global = |name: &str, default: f32| {
            world
                .ids_with_signature(*b"GLOB")
                .into_iter()
                .find(|&g| {
                    world
                        .edid_of(g)
                        .is_some_and(|e| e.eq_ignore_ascii_case(name))
                })
                .and_then(|g| {
                    world
                        .with_record(g, |_, body| {
                            <sky_records::Glob as sky_records::RecordView>::decode(body, false)
                                .ok()
                                .and_then(|g| g.value)
                        })?
                        .ok()
                        .flatten()
                })
                .unwrap_or(default)
        };
        StartDate::new(
            global("GameDay", 17.0),
            global("GameMonth", 7.0),
            global("GameYear", 201.0),
        )
    }

    /// The season `days` game days after the start: 0 spring (First Seed
    /// to Second Seed) to 3 winter. TODO(unverified): which months the
    /// harvest chances of spring are for.
    pub fn season(self, days: f64) -> usize {
        let passed = if days.is_finite() && days > 0.0 {
            days.min(f64::from(u32::MAX / 2)) as u32
        } else {
            0
        };
        let mut day = (self.day_of_year + passed) % YEAR;
        let mut month = 0;
        for (_, length) in MONTHS {
            if day < length {
                break;
            }
            day -= length;
            month += 1;
        }
        ((month + 10) % 12) / 3
    }

    /// The date `days` game days after the start (a fraction of a day is
    /// ignored; a negative or not-a-number count is the start).
    pub fn date_text(self, days: f64) -> String {
        let passed = if days.is_finite() && days > 0.0 {
            // A save's clock cannot reach u32::MAX days; clamp rather than wrap.
            days.min(f64::from(u32::MAX / 2)) as u32
        } else {
            0
        };
        let total = self.day_of_year + passed;
        let year = self.year + total / YEAR;
        let mut day = total % YEAR;
        let weekday = WEEKDAYS[((START_WEEKDAY + passed) % 7) as usize];
        for (name, length) in MONTHS {
            if day < length {
                return format!("{weekday}, {} {name}, 4E {year}", day + 1);
            }
            day -= length;
        }
        // Unreachable: the months add up to a year.
        format!("{weekday}, 4E {year}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_starts_on_the_17th_of_last_seed() {
        assert_eq!(
            StartDate::default().date_text(0.4),
            "Morndas, 17 Last Seed, 4E 201"
        );
        assert_eq!(
            StartDate::default().date_text(-3.0),
            "Morndas, 17 Last Seed, 4E 201"
        );
        assert_eq!(
            StartDate::default().date_text(f64::NAN),
            "Morndas, 17 Last Seed, 4E 201"
        );
    }

    #[test]
    fn the_days_roll_into_the_next_month_and_year() {
        // 17 Last Seed + 14 days = 31 Last Seed; one more is Hearthfire.
        assert_eq!(
            StartDate::default().date_text(14.0),
            "Morndas, 31 Last Seed, 4E 201"
        );
        assert_eq!(
            StartDate::default().date_text(15.0),
            "Tirdas, 1 Hearthfire, 4E 201"
        );
        // The rest of the year: 365 - 228 days to the first of 4E 202.
        assert_eq!(
            StartDate::default().date_text(137.0),
            "Fredas, 1 Morning Star, 4E 202"
        );
        assert_eq!(
            StartDate::default().date_text(137.0 + 365.0),
            "Loredas, 1 Morning Star, 4E 203"
        );
    }

    #[test]
    fn the_start_follows_the_globals_and_stays_in_the_calendar() {
        // The 1st of Morning Star, 4E 202.
        let s = StartDate::new(1.0, 0.0, 202.0);
        assert_eq!(s.date_text(0.0), "Morndas, 1 Morning Star, 4E 202");
        // The 30th of Sun's Dawn does not exist (28 days): the last one.
        assert_eq!(
            StartDate::new(30.0, 1.0, 201.0).date_text(0.0),
            "Morndas, 28 Sun's Dawn, 4E 201"
        );
        // A month out of range is the last; a day of 0 the first.
        assert_eq!(
            StartDate::new(0.0, 40.0, 201.0).date_text(0.0),
            "Morndas, 1 Evening Star, 4E 201"
        );
        assert_eq!(
            StartDate::new(f32::NAN, f32::NAN, f32::NAN).date_text(0.0),
            "Morndas, 1 Morning Star, 4E 0"
        );
        assert_eq!(StartDate::default(), StartDate::new(17.0, 7.0, 201.0));
    }

    #[test]
    fn a_huge_count_does_not_panic() {
        assert!(StartDate::default().date_text(1e300).contains("4E"));
    }

    #[test]
    fn the_seasons_are_the_months_by_threes_from_first_seed() {
        // The game starts in Last Seed, the summer's last month.
        let start = StartDate::default();
        assert_eq!(start.season(0.0), 1);
        assert_eq!(start.season(15.0), 2, "Hearthfire");
        let new_year = StartDate::new(1.0, 0.0, 202.0);
        assert_eq!(new_year.season(0.0), 3, "Morning Star");
        assert_eq!(new_year.season(59.0), 0, "First Seed");
        assert_eq!(start.season(f64::NAN), 1);
    }
}

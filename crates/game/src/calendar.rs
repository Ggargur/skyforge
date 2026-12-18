//! The date the tween menu shows ("Morndas, 17 Last Seed, 4E 201").
//!
//! The game counts days from its start (`GameDaysPassed`); the calendar is
//! the one of Tamriel: twelve months of the usual lengths and seven days
//! of the week. `TODO(unverified)`: the starting date (the 17th of Last
//! Seed, 4E 201), the weekday it falls on (Morndas) and the order of the
//! text come from memory of the game, not from a public source read here.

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
/// The day of the year (from 0) the game starts on: the 17th of Last
/// Seed.
const START_DAY_OF_YEAR: u32 = 31 + 28 + 31 + 30 + 31 + 30 + 31 + 16;
/// The year it starts in (4E).
const START_YEAR: u32 = 201;
/// The weekday the start falls on (index into [`WEEKDAYS`]): Morndas.
const START_WEEKDAY: u32 = 1;

/// The date `days` game days after the start (a fraction of a day is
/// ignored; a negative or not-a-number count is the start).
pub fn date_text(days: f64) -> String {
    let passed = if days.is_finite() && days > 0.0 {
        // A save's clock cannot reach u32::MAX days; clamp rather than wrap.
        days.min(f64::from(u32::MAX / 2)) as u32
    } else {
        0
    };
    let total = START_DAY_OF_YEAR + passed;
    let year = START_YEAR + total / YEAR;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_game_starts_on_the_17th_of_last_seed() {
        assert_eq!(date_text(0.4), "Morndas, 17 Last Seed, 4E 201");
        assert_eq!(date_text(-3.0), "Morndas, 17 Last Seed, 4E 201");
        assert_eq!(date_text(f64::NAN), "Morndas, 17 Last Seed, 4E 201");
    }

    #[test]
    fn the_days_roll_into_the_next_month_and_year() {
        // 17 Last Seed + 14 days = 31 Last Seed; one more is Hearthfire.
        assert_eq!(date_text(14.0), "Morndas, 31 Last Seed, 4E 201");
        assert_eq!(date_text(15.0), "Tirdas, 1 Hearthfire, 4E 201");
        // The rest of the year: 365 - 228 days to the first of 4E 202.
        assert_eq!(date_text(137.0), "Fredas, 1 Morning Star, 4E 202");
        assert_eq!(date_text(137.0 + 365.0), "Loredas, 1 Morning Star, 4E 203");
    }

    #[test]
    fn a_huge_count_does_not_panic() {
        assert!(date_text(1e300).contains("4E"));
    }
}

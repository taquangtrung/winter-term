//! [`Date`]: a day of the proleptic Gregorian calendar, and [`Weekday`].

use std::fmt;

use crate::format::{self, Clock};

// ========================================================================
// Constants
// ========================================================================

/// The earliest year a [`Date`] holds.
const MIN_YEAR: i32 = -9999;

/// The latest year a [`Date`] holds.
const MAX_YEAR: i32 = 9999;

/// The months' names, January first.
pub(crate) const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The days of a 400-year cycle, after which the calendar repeats.
const DAYS_PER_ERA: i64 = 146_097;

/// The days from 0000-03-01, where the calculation's years start, to
/// 1970-01-01.
const EPOCH_FROM_MARCH_ZERO: i64 = 719_468;

/// The weekday of 1970-01-01, counted from Monday.
const EPOCH_WEEKDAY: i64 = 3;

// ========================================================================
// Data Structures
// ========================================================================

/// A day of the proleptic Gregorian calendar, from year -9999 to 9999.
/// Dates order by time.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

/// A day of the week.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Weekday {
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

// ========================================================================
// Date Implementations
// ========================================================================

impl Date {
    /// The date `year`-`month`-`day`, `None` when there is no such day.
    pub fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        let valid = (MIN_YEAR..=MAX_YEAR).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day);
        valid.then_some(Self {
            year,
            month: month as u8,
            day: day as u8,
        })
    }

    /// The date `days` after 1970-01-01, before it when negative.
    pub fn from_days(days: i64) -> Option<Self> {
        let days = days.checked_add(EPOCH_FROM_MARCH_ZERO)?;
        let era = days.div_euclid(DAYS_PER_ERA);
        let of_era = days.rem_euclid(DAYS_PER_ERA);
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month_from_march = (5 * of_year + 2) / 153;
        let day = of_year - (153 * month_from_march + 2) / 5 + 1;
        let month = match month_from_march {
            0..=9 => month_from_march + 3,
            _ => month_from_march - 9,
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Self::new(i32::try_from(year).ok()?, month as u32, day as u32)
    }

    /// The days from 1970-01-01 to this date, negative before it.
    pub fn days(self) -> i64 {
        let (month, day) = (i64::from(self.month), i64::from(self.day));
        let year = i64::from(self.year) - i64::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month_from_march = (month + 9) % 12;
        let of_year = (153 * month_from_march + 2) / 5 + day - 1;
        let of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year;
        era * DAYS_PER_ERA + of_era - EPOCH_FROM_MARCH_ZERO
    }

    /// The year.
    pub fn year(self) -> i32 {
        self.year
    }

    /// The month, 1 to 12.
    pub fn month(self) -> u32 {
        u32::from(self.month)
    }

    /// The day of the month, from 1.
    pub fn day(self) -> u32 {
        u32::from(self.day)
    }

    /// The day of the week.
    pub fn weekday(self) -> Weekday {
        Weekday::ALL[(self.days() + EPOCH_WEEKDAY).rem_euclid(7) as usize]
    }

    /// The date `days` later, earlier when negative; `None` past the
    /// years a date holds.
    pub fn add_days(self, days: i64) -> Option<Self> {
        Self::from_days(self.days().checked_add(days)?)
    }

    /// The same day `months` later, earlier when negative, or the month's
    /// last day where it is shorter (January 31 and a month is February's
    /// last); `None` past the years a date holds.
    pub fn add_months(self, months: i32) -> Option<Self> {
        let index = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let year = i32::try_from(index.div_euclid(12)).ok()?;
        let month = index.rem_euclid(12) as u32 + 1;
        let day = self.day().min(days_in_month(year, month));
        Self::new(year, month, day)
    }

    /// The date `text` writes as `YYYY-MM-DD`, the month and day in one or
    /// two digits.
    pub fn parse(text: &str) -> Option<Self> {
        let (year, rest) = split_year(text)?;
        let (month, day) = rest.strip_prefix('-')?.split_once('-')?;
        Self::new(year, small_number(month)?, small_number(day)?)
    }

    /// This date written as `pattern` says, in `strftime`'s codes: see
    /// [`DateTime::format`](crate::DateTime::format). A time of day reads as
    /// midnight, and an offset as none.
    pub fn format(self, pattern: &str) -> String {
        format::format(pattern, self, Clock::default())
    }
}

impl Default for Date {
    /// 1970-01-01.
    fn default() -> Self {
        Self {
            year: 1970,
            month: 1,
            day: 1,
        }
    }
}

impl fmt::Display for Date {
    /// `YYYY-MM-DD`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format("%Y-%m-%d"))
    }
}

// ========================================================================
// Weekday Implementations
// ========================================================================

impl Weekday {
    /// Every weekday, Monday first.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// The days from Monday to this day: 0 for Monday, 6 for Sunday.
    pub fn days_from_monday(self) -> u32 {
        self as u32
    }

    /// The day's name in English.
    pub fn name(self) -> &'static str {
        match self {
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
            Self::Sunday => "Sunday",
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The days `month` of `year` has.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The month `name` names, 1 to 12: in English, in full or by its first
/// three letters, in any case.
pub fn month_named(name: &str) -> Option<u32> {
    MONTH_NAMES
        .iter()
        .position(|month| {
            name.eq_ignore_ascii_case(month) || name.eq_ignore_ascii_case(&month[..3])
        })
        .map(|index| index as u32 + 1)
}

/// Whether `year` has a February 29.
fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// The year `text` opens with, a sign allowed, and what follows it.
pub(crate) fn split_year(text: &str) -> Option<(i32, &str)> {
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let digits = unsigned.bytes().take_while(u8::is_ascii_digit).count();
    let end = text.len() - unsigned.len() + digits;
    (digits > 0).then_some(())?;
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// `text` as a number of one or two digits.
pub(crate) fn small_number(text: &str) -> Option<u32> {
    let digits = (1..=2).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> Date {
        Date::new(year, month, day).expect("a date")
    }

    #[test]
    fn test_days_count_from_1970_across_leap_days_and_before_it() {
        assert_eq!(date(1970, 1, 1).days(), 0);
        assert_eq!(date(1969, 12, 31).days(), -1);
        assert_eq!(date(2000, 3, 1).days() - date(2000, 2, 28).days(), 2);
        assert_eq!(date(1900, 3, 1).days() - date(1900, 2, 28).days(), 1);
        assert_eq!(date(2026, 12, 13).days(), 20_800);
        for days in (-800_000..800_000).step_by(997) {
            let back = Date::from_days(days).expect("in range");
            assert_eq!(back.days(), days, "{back}");
        }
    }

    #[test]
    fn test_weekdays_follow_the_calendar() {
        assert_eq!(date(1970, 1, 1).weekday(), Weekday::Thursday);
        assert_eq!(date(2026, 12, 13).weekday(), Weekday::Sunday);
        assert_eq!(date(1969, 12, 29).weekday(), Weekday::Monday);
    }

    #[test]
    fn test_a_month_later_keeps_the_day_or_takes_the_month_s_last() {
        assert_eq!(date(2026, 1, 31).add_months(1), Some(date(2026, 2, 28)));
        assert_eq!(date(2028, 1, 31).add_months(1), Some(date(2028, 2, 29)));
        assert_eq!(date(2026, 11, 15).add_months(3), Some(date(2027, 2, 15)));
        assert_eq!(date(2026, 1, 15).add_months(-1), Some(date(2025, 12, 15)));
        assert_eq!(date(9999, 12, 1).add_months(1), None);
    }

    #[test]
    fn test_only_real_days_parse() {
        assert_eq!(Date::parse("2026-12-13"), Some(date(2026, 12, 13)));
        assert_eq!(Date::parse("2026-2-3"), Some(date(2026, 2, 3)));
        assert_eq!(Date::parse("2026-02-30"), None);
        assert_eq!(Date::parse("2026-12-13x"), None);
        assert_eq!(Date::parse("2026-123-1"), None);
        assert_eq!(Date::parse("December"), None);
    }

    #[test]
    fn test_months_are_named_in_full_or_short_in_any_case() {
        assert_eq!(month_named("December"), Some(12));
        assert_eq!(month_named("dec"), Some(12));
        assert_eq!(month_named("Decem"), None);
    }
}

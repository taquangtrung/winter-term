//! [`DateTime`]: a moment as a clock some offset from UTC reads it.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::date::{Date, small_number, split_year};
use crate::format::{self, Clock, SECONDS_PER_HOUR, SECONDS_PER_MINUTE};
use crate::local::local_offset;

// ========================================================================
// Constants
// ========================================================================

/// The seconds of a day.
const SECONDS_PER_DAY: i64 = 86_400;

/// The milliseconds of a second.
const MILLIS_PER_SECOND: i64 = 1000;

/// The nanoseconds of a millisecond.
const NANOS_PER_MILLI: u32 = 1_000_000;

/// The digits of a fraction of a second kept, to the nanosecond.
const NANO_DIGITS: usize = 9;

// ========================================================================
// Data Structures
// ========================================================================

/// A moment, to the nanosecond, as a clock `offset` seconds ahead of UTC
/// reads it. Two equal moments read at different offsets are not equal.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DateTime {
    date: Date,
    nanos: u32,
    offset: i32,
    seconds: u32,
}

// ========================================================================
// DateTime Implementations
// ========================================================================

impl DateTime {
    /// The moment `seconds` after 1970-01-01T00:00:00Z as a clock `offset`
    /// seconds ahead of UTC reads it; `None` past the years a date holds or
    /// for an offset of a day or more.
    pub fn from_unix(seconds: i64, offset: i32) -> Option<Self> {
        Self::from_unix_millis(seconds.checked_mul(MILLIS_PER_SECOND)?, offset)
    }

    /// The moment `millis` milliseconds after 1970-01-01T00:00:00Z, as
    /// [`from_unix`](Self::from_unix) reads it.
    pub fn from_unix_millis(millis: i64, offset: i32) -> Option<Self> {
        let nanos = millis.rem_euclid(MILLIS_PER_SECOND) as u32 * NANOS_PER_MILLI;
        Self::at(millis.div_euclid(MILLIS_PER_SECOND), nanos, offset)
    }

    /// Now, by the local clock.
    pub fn now_local() -> Self {
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let seconds = i64::try_from(since.as_secs()).unwrap_or_default();
        Self::at(seconds, since.subsec_nanos(), local_offset(seconds))
            .or_else(|| Self::at(seconds, since.subsec_nanos(), 0))
            .unwrap_or_else(Self::epoch)
    }

    /// The moment `text` writes in ISO 8601 (RFC 3339 among them): a date,
    /// `T` or a space, `HH:MM`, then optionally `:SS` and a fraction, and an
    /// offset (`Z`, `+HH:MM`, `+HHMM`). With no offset it reads as UTC.
    pub fn parse(text: &str) -> Option<Self> {
        let (year, rest) = split_year(text)?;
        let (month, rest) = rest.strip_prefix('-')?.split_once('-')?;
        let date = Date::new(year, small_number(month)?, two_digits(rest)?)?;
        let rest = rest[2..].strip_prefix(['T', 't', ' '])?;
        let hour = two_digits(rest)?;
        let rest = rest[2..].strip_prefix(':')?;
        let minute = two_digits(rest)?;
        let mut rest = &rest[2..];
        let mut second = 0;
        let mut nanos = 0;
        if let Some(after) = rest.strip_prefix(':') {
            second = two_digits(after)?;
            rest = &after[2..];
            if let Some(after) = rest.strip_prefix(['.', ',']) {
                let digits = after.bytes().take_while(u8::is_ascii_digit).count();
                (digits > 0).then_some(())?;
                nanos = fraction_nanos(&after[..digits]);
                rest = &after[digits..];
            }
        }
        let offset = parse_offset(rest)?;
        (hour < 24 && minute < 60 && second < 60).then_some(())?;
        let seconds = hour * SECONDS_PER_HOUR + minute * SECONDS_PER_MINUTE + second;
        let local = date.days() * SECONDS_PER_DAY + i64::from(seconds);
        Self::at(local - i64::from(offset), nanos, offset)
    }

    /// The seconds from 1970-01-01T00:00:00Z to this moment.
    pub fn unix(&self) -> i64 {
        self.date.days() * SECONDS_PER_DAY + i64::from(self.seconds) - i64::from(self.offset)
    }

    /// The milliseconds from 1970-01-01T00:00:00Z to this moment.
    pub fn unix_millis(&self) -> i64 {
        self.unix() * MILLIS_PER_SECOND + i64::from(self.nanos / NANOS_PER_MILLI)
    }

    /// The day the clock reads.
    pub fn date(&self) -> Date {
        self.date
    }

    /// How far ahead of UTC the clock is, in seconds.
    pub fn offset(&self) -> i32 {
        self.offset
    }

    /// This moment written as `pattern` says, in `strftime`'s codes:
    ///
    /// - `%Y` the year, `%m` the month, `%d` the day, `%H` `%M` `%S` the
    ///   hour, minute, and second, each two digits; `%-m`, `%-d`, and the
    ///   like without the leading zero.
    /// - `%B` and `%b` the month's name in full and short, `%A` and `%a`
    ///   the weekday's.
    /// - `%.3f` the milliseconds after a dot, `%z` the offset as `+HHMM`,
    ///   `%:z` as `+HH:MM`, `%%` a percent sign.
    ///
    /// Any other code is written as it is.
    pub fn format(&self, pattern: &str) -> String {
        let clock = Clock {
            nanos: self.nanos,
            offset: Some(self.offset),
            seconds: self.seconds,
        };
        format::format(pattern, self.date, clock)
    }

    /// The moment `seconds` and `nanos` after 1970-01-01T00:00:00Z at
    /// `offset`.
    fn at(seconds: i64, nanos: u32, offset: i32) -> Option<Self> {
        (i64::from(offset).abs() < SECONDS_PER_DAY).then_some(())?;
        let local = seconds.checked_add(i64::from(offset))?;
        Some(Self {
            date: Date::from_days(local.div_euclid(SECONDS_PER_DAY))?,
            nanos,
            offset,
            seconds: local.rem_euclid(SECONDS_PER_DAY) as u32,
        })
    }

    /// 1970-01-01T00:00:00Z.
    fn epoch() -> Self {
        Self {
            date: Date::default(),
            nanos: 0,
            offset: 0,
            seconds: 0,
        }
    }
}

impl fmt::Display for DateTime {
    /// RFC 3339, to the millisecond: `2026-12-13T09:30:00.000+07:00`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format("%Y-%m-%dT%H:%M:%S%.3f%:z"))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The two digits `text` opens with.
fn two_digits(text: &str) -> Option<u32> {
    let digits = text.get(..2)?;
    digits
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| digits.parse().ok())?
}

/// The nanoseconds a fraction of a second's `digits` say, past the ninth
/// dropped.
fn fraction_nanos(digits: &str) -> u32 {
    let kept = &digits[..digits.len().min(NANO_DIGITS)];
    let value: u32 = kept.parse().unwrap_or_default();
    value * 10u32.pow((NANO_DIGITS - kept.len()) as u32)
}

/// The offset `text` is, in seconds ahead of UTC: `Z`, `+HH:MM`, `+HHMM`,
/// or nothing for UTC; `None` for anything else.
fn parse_offset(text: &str) -> Option<i32> {
    if text.is_empty() || text.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let sign = match text.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let rest = &text[1..];
    let hours = two_digits(rest)?;
    let minutes = rest[2..].strip_prefix(':').unwrap_or(&rest[2..]);
    (minutes.len() == 2 && minutes.bytes().all(|byte| byte.is_ascii_digit())).then_some(())?;
    let minutes = two_digits(minutes)?;
    (hours < 24 && minutes < 60).then_some(())?;
    Some(sign * (hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE) as i32)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rfc3339_reads_to_the_moment_it_names_at_any_offset() {
        let utc = DateTime::parse("2026-12-13T02:00:00Z").expect("parses");
        let east = DateTime::parse("2026-12-13T09:00:00+07:00").expect("parses");
        let west = DateTime::parse("2026-12-12T21:30:00-0430").expect("parses");
        assert_eq!(utc.unix(), 1_797_127_200);
        assert_eq!(east.unix(), utc.unix());
        assert_eq!(west.unix(), utc.unix());
        assert_eq!(east.offset(), 7 * 3600);
        assert_eq!(east.date(), Date::new(2026, 12, 13).expect("a date"));
    }

    #[test]
    fn test_fractions_and_the_shorter_forms_parse() {
        let at = DateTime::parse("2026-12-13T02:00:00.1234567891Z").expect("parses");
        assert_eq!(at.unix_millis(), 1_797_127_200_123);
        assert_eq!(at.format("%.3f"), ".123");
        let naive = DateTime::parse("2026-12-13 02:00").expect("parses");
        assert_eq!(naive.unix(), 1_797_127_200);
        for wrong in [
            "2026-12-13",
            "2026-12-13T24:00:00Z",
            "2026-12-13T02:00:00+7",
            "2026-12-13T02:00:00.Z",
            "2026-12-13T2:00:00Z",
            "2026-12-13T02:00:00Zjunk",
        ] {
            assert_eq!(DateTime::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn test_unix_time_reads_at_its_offset_and_round_trips() {
        let at = DateTime::from_unix(1_797_127_200, -3 * 3600).expect("in range");
        assert_eq!(at.format("%Y-%m-%d %H:%M %z"), "2026-12-12 23:00 -0300");
        assert_eq!(at.unix(), 1_797_127_200);
        let before = DateTime::from_unix_millis(-1, 0).expect("in range");
        assert_eq!(before.to_string(), "1969-12-31T23:59:59.999+00:00");
        assert_eq!(before.unix_millis(), -1);
        assert_eq!(DateTime::from_unix(0, 86_400), None);
    }
}

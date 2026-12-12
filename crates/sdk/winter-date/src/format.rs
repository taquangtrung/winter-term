//! Writing a date and time the way a `strftime` pattern says.

use std::fmt::Write;

use crate::date::{Date, MONTH_NAMES};

// ========================================================================
// Constants
// ========================================================================

/// The seconds of an hour.
pub(crate) const SECONDS_PER_HOUR: u32 = 3600;

/// The seconds of a minute.
pub(crate) const SECONDS_PER_MINUTE: u32 = 60;

/// The nanoseconds of a millisecond.
const NANOS_PER_MILLI: u32 = 1_000_000;

// ========================================================================
// Data Structures
// ========================================================================

/// The time of day a pattern writes, and the offset from UTC when there
/// is one.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Clock {
    /// The nanoseconds past `seconds`.
    pub(crate) nanos: u32,
    /// How far ahead of UTC the clock is, in seconds.
    pub(crate) offset: Option<i32>,
    /// The seconds since midnight.
    pub(crate) seconds: u32,
}

// ========================================================================
// Functions
// ========================================================================

/// `date` at `clock` written as `pattern` says. See
/// [`DateTime::format`](crate::DateTime::format) for the codes; any other
/// is written as it is.
pub(crate) fn format(pattern: &str, date: Date, clock: Clock) -> String {
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let rest = chars.as_str();
        let (code, unpadded) = match rest.strip_prefix('-') {
            Some(after) => (after, true),
            None => (rest, false),
        };
        let (written, taken) = write_code(&mut out, code, unpadded, date, clock);
        match written {
            true => chars = code[taken..].chars(),
            false => out.push('%'),
        }
    }
    out
}

/// Writes the value `code` opens with, unpadded when asked; whether it
/// was a code, and how many bytes of `code` it took.
fn write_code(
    out: &mut String,
    code: &str,
    unpadded: bool,
    date: Date,
    clock: Clock,
) -> (bool, usize) {
    let number = |out: &mut String, value: u32| match unpadded {
        true => write!(out, "{value}"),
        false => write!(out, "{value:02}"),
    };
    let hour = clock.seconds / SECONDS_PER_HOUR;
    let minute = clock.seconds % SECONDS_PER_HOUR / SECONDS_PER_MINUTE;
    let second = clock.seconds % SECONDS_PER_MINUTE;
    let month_name = MONTH_NAMES[date.month() as usize - 1];
    let weekday_name = date.weekday().name();
    if let Some(after) = code.strip_prefix(".3f") {
        let _ = write!(out, ".{:03}", clock.nanos / NANOS_PER_MILLI);
        return (true, code.len() - after.len());
    }
    if code.starts_with(":z") {
        write_offset(out, clock.offset, ":");
        return (true, 2);
    }
    let Some(first) = code.chars().next() else {
        return (false, 0);
    };
    let _ = match first {
        'Y' => match date.year() {
            year @ 0.. => write!(out, "{year:04}"),
            year => write!(out, "-{:04}", year.unsigned_abs()),
        },
        'm' => number(out, date.month()),
        'd' => number(out, date.day()),
        'H' => number(out, hour),
        'M' => number(out, minute),
        'S' => number(out, second),
        'B' => write!(out, "{month_name}"),
        'b' => write!(out, "{}", &month_name[..3]),
        'A' => write!(out, "{weekday_name}"),
        'a' => write!(out, "{}", &weekday_name[..3]),
        'z' => {
            write_offset(out, clock.offset, "");
            Ok(())
        }
        '%' => write!(out, "%"),
        _ => return (false, 0),
    };
    (true, first.len_utf8())
}

/// Writes `offset` as `+HHMM`, `separator` between the hours and the
/// minutes; nothing when there is none.
fn write_offset(out: &mut String, offset: Option<i32>, separator: &str) {
    let Some(offset) = offset else {
        return;
    };
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.unsigned_abs() / SECONDS_PER_MINUTE;
    let _ = write!(
        out,
        "{sign}{:02}{separator}{:02}",
        minutes / 60,
        minutes % 60
    );
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> Date {
        Date::new(2026, 3, 5).expect("a date")
    }

    fn clock() -> Clock {
        Clock {
            nanos: 42_000_000,
            offset: Some(-(5 * 3600 + 30 * 60)),
            seconds: 7 * 3600 + 8 * 60 + 9,
        }
    }

    #[test]
    fn test_each_code_writes_its_part() {
        let written = format(
            "%A, %B %-d, %Y (%a %b %d) %H:%M:%S%.3f %z %:z 100%%",
            day(),
            clock(),
        );
        assert_eq!(
            written,
            "Thursday, March 5, 2026 (Thu Mar 05) 07:08:09.042 -0530 -05:30 100%"
        );
    }

    #[test]
    fn test_unknown_codes_and_a_lone_percent_are_written_as_they_are() {
        assert_eq!(format("%Q %-Q 5%", day(), clock()), "%Q %-Q 5%");
        assert_eq!(format("%Y\u{2009}%-m", day(), clock()), "2026\u{2009}3");
    }

    #[test]
    fn test_a_date_has_no_offset_to_write() {
        assert_eq!(format("%Y%m%d %z", day(), Clock::default()), "20260305 ");
    }
}

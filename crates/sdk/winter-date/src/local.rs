//! The local clock's offset from UTC, asked of the operating system, which
//! knows the time zone and its daylight saving.

// ========================================================================
// Functions
// ========================================================================

/// How far ahead of UTC the local clock was, in seconds, at `at` seconds
/// after 1970-01-01T00:00:00Z; 0 where the system cannot say.
#[cfg(unix)]
pub fn local_offset(at: i64) -> i32 {
    let Some(at) = libc::time_t::try_from(at).ok() else {
        return 0;
    };
    // SAFETY: `tm` is plain data, valid when zeroed.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live values of the types it takes, and
    // `localtime_r` writes only to `tm`.
    let converted = unsafe { libc::localtime_r(&at, &mut tm) };
    match converted.is_null() {
        true => 0,
        false => i32::try_from(tm.tm_gmtoff).unwrap_or_default(),
    }
}

/// How far ahead of UTC the local clock was, in seconds, at `at` seconds
/// after 1970-01-01T00:00:00Z; 0 where the system cannot say.
#[cfg(windows)]
pub fn local_offset(at: i64) -> i32 {
    // TODO(windows): compile-checked only; untested on Windows.
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };

    /// The seconds from 1601-01-01, where Windows counts from, to 1970.
    const SECONDS_TO_1970: i64 = 11_644_473_600;
    /// The ticks of a second, Windows counting in 100 nanoseconds.
    const TICKS_PER_SECOND: i64 = 10_000_000;

    let ticks =
        |time: &FILETIME| (i64::from(time.dwHighDateTime) << 32) | i64::from(time.dwLowDateTime);
    let Some(utc_ticks) = at
        .checked_add(SECONDS_TO_1970)
        .and_then(|seconds| seconds.checked_mul(TICKS_PER_SECOND))
        .filter(|ticks| *ticks >= 0)
    else {
        return 0;
    };
    let utc = FILETIME {
        dwLowDateTime: utc_ticks as u32,
        dwHighDateTime: (utc_ticks >> 32) as u32,
    };
    let mut utc_parts = SYSTEMTIME::default();
    let mut local_parts = SYSTEMTIME::default();
    let mut local = FILETIME::default();
    // SAFETY: every pointer is to a live value of the type it takes; a
    // null time zone is the current one.
    let converted = unsafe {
        FileTimeToSystemTime(&utc, &mut utc_parts) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_parts, &mut local_parts) != 0
            && SystemTimeToFileTime(&local_parts, &mut local) != 0
    };
    match converted {
        true => i32::try_from((ticks(&local) - utc_ticks) / TICKS_PER_SECOND).unwrap_or_default(),
        false => 0,
    }
}

/// How far ahead of UTC the local clock was, in seconds, at `at` seconds
/// after 1970-01-01T00:00:00Z; 0 where the system cannot say.
#[cfg(not(any(unix, windows)))]
pub fn local_offset(_at: i64) -> i32 {
    0
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn test_the_offset_is_the_one_date_reports() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("after 1970")
            .as_secs() as i64;
        let reported = Command::new("date").arg("+%z").output().expect("date runs");
        let reported = String::from_utf8(reported.stdout).expect("text");
        let reported = reported.trim();
        let sign = if reported.starts_with('-') { -1 } else { 1 };
        let hours: i32 = reported[1..3].parse().expect("hours");
        let minutes: i32 = reported[3..5].parse().expect("minutes");
        assert_eq!(local_offset(now), sign * (hours * 3600 + minutes * 60));
    }
}

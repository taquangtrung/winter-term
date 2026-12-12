//! Dates and times as Winter reads and writes them: a calendar [`Date`],
//! a [`DateTime`] read at an offset from UTC, `strftime`'s common codes in
//! English, ISO 8601 and RFC 3339, and the local clock's offset from the
//! operating system.
//!
//! There are no time zones beyond the offset in force at a moment, which is
//! what a clock shows: [`local_offset`] asks the system for it. Builds for
//! WebAssembly, where the local offset is 0 and an extension asks its host.

mod date;
mod date_time;
mod format;
mod local;

pub use date::{Date, Weekday, days_in_month, month_named};
pub use date_time::DateTime;
pub use local::local_offset;

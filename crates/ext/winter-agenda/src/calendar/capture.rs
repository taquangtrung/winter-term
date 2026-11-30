//! Adding an event from anywhere ("New Calendar Event"): Winter's picker
//! reads what is typed as a day, a time, and a title (`tomorrow 14:00-15:00
//! Dentist`), shows how it read it, and `Enter` adds it under that day.

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use winter_ext_api::{Host, PickerEvent, PickerRow, PickerSpec, open_picker};

use super::store::CalendarStore;

// ========================================================================
// Constants
// ========================================================================

/// What the picker asking for the event is headed by.
const PICKER_TITLE: &str = "New Calendar Event";

/// What stands between the parts of the event read back.
const PART_SEPARATOR: &str = " \u{00b7} ";

/// What an event with no time is read back as.
const ALL_DAY: &str = "All day";

/// How many days a week has, for the next of a weekday named.
const WEEK_DAYS: i64 = 7;

// ========================================================================
// Data Structures
// ========================================================================

/// An event as typed: its day, its time if any, and its title.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Draft {
    date: NaiveDate,
    /// `HH:MM`, or `HH:MM-HH:MM`; `None` for all day.
    time: Option<String>,
    title: String,
}

// ========================================================================
// Draft Implementations
// ========================================================================

impl Draft {
    /// `text` read as an event, from `today`: a day first or a time first,
    /// each optional (`today`, `tomorrow`, a weekday's name or its first
    /// three letters for the next one, or `YYYY-MM-DD`; `9:30` or
    /// `14:00-15:00`), then the title. `None` with no title left.
    fn read(text: &str, today: NaiveDate) -> Option<Self> {
        let mut words = text.split_whitespace().peekable();
        let mut date = None;
        let mut time = None;
        while let Some(word) = words.peek() {
            if date.is_none()
                && let Some(day) = day_of(word, today)
            {
                date = Some(day);
            } else if time.is_none()
                && let Some(read) = time_of(word)
            {
                time = Some(read);
            } else {
                break;
            }
            words.next();
        }
        let title = words.collect::<Vec<_>>().join(" ");
        (!title.is_empty()).then(|| Self {
            date: date.unwrap_or(today),
            time,
            title,
        })
    }

    /// The line the calendar file keeps it as, after its `- `.
    fn line(&self) -> String {
        match &self.time {
            Some(time) => format!("{time} {}", self.title),
            None => self.title.clone(),
        }
    }

    /// How it was read, for the picker's row: `Tue, Dec 1 · 14:00-15:00 ·
    /// Dentist`.
    fn preview(&self) -> String {
        [
            self.date.format("%a, %b %-d").to_string(),
            self.time.clone().unwrap_or_else(|| ALL_DAY.to_string()),
            self.title.clone(),
        ]
        .join(PART_SEPARATOR)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Ask for an event in Winter's picker, read from `today`, then add it to
/// `store`'s calendar under its day.
pub fn new_event(host: &mut dyn Host, store: CalendarStore, today: NaiveDate) {
    let spec = PickerSpec::new(PICKER_TITLE).hearing_query();
    let mut draft: Option<Draft> = None;
    open_picker(
        host,
        spec,
        Box::new(move |host, picker, event| match event {
            PickerEvent::Query(query) => {
                draft = Draft::read(&query, today);
                host.push_rows(picker, rows_for(draft.as_ref()), true);
            }
            PickerEvent::Chosen(_) => {
                let Some(draft) = draft.as_ref() else {
                    return;
                };
                match store.add_event(draft.date, &draft.line()) {
                    Ok(_) => host.notify(&format!("Added: {}", draft.preview())),
                    Err(err) => host.notify(&format!("Failed to add the event: {err}")),
                }
            }
            _ => {}
        }),
    );
}

/// The one row offered for `draft`, read back; none without one.
fn rows_for(draft: Option<&Draft>) -> Vec<PickerRow> {
    draft
        .map(|draft| PickerRow::new(draft.preview()).with_description("Enter: add to the calendar"))
        .into_iter()
        .collect()
}

/// The day `word` names, from `today`: `today`, `tomorrow`, the next of a
/// weekday (today on that weekday), or an ISO date.
fn day_of(word: &str, today: NaiveDate) -> Option<NaiveDate> {
    let word = word.to_lowercase();
    match word.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.succ_opt(),
        _ => {}
    }
    if let Ok(date) = NaiveDate::parse_from_str(&word, "%Y-%m-%d") {
        return Some(date);
    }
    let weekday = weekday_of(&word)?;
    let ahead = (i64::from(weekday.num_days_from_monday())
        - i64::from(today.weekday().num_days_from_monday()))
    .rem_euclid(WEEK_DAYS);
    today.checked_add_signed(Duration::days(ahead))
}

/// The weekday `word` names, in full or by its first three letters.
fn weekday_of(word: &str) -> Option<Weekday> {
    let days = [
        ("monday", Weekday::Mon),
        ("tuesday", Weekday::Tue),
        ("wednesday", Weekday::Wed),
        ("thursday", Weekday::Thu),
        ("friday", Weekday::Fri),
        ("saturday", Weekday::Sat),
        ("sunday", Weekday::Sun),
    ];
    let short = |name: &str| name.get(..3) == Some(word);
    days.iter()
        .find(|(name, _)| *name == word || short(name))
        .map(|(_, day)| *day)
}

/// `word` read as a time, `9:30` or `14:00-15:00`, written back as the
/// calendar keeps it (`09:30`, `14:00-15:00`).
fn time_of(word: &str) -> Option<String> {
    match word.split_once('-') {
        Some((start, end)) => Some(format!("{}-{}", clock_of(start)?, clock_of(end)?)),
        None => clock_of(word),
    }
}

/// `word` read as a time of day, `H:MM` or `HH:MM`, as `HH:MM`.
fn clock_of(word: &str) -> Option<String> {
    let (hours, minutes) = word.split_once(':')?;
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok().filter(|_| minutes.len() == 2)?;
    (hours < 24 && minutes < 60).then(|| format!("{hours:02}:{minutes:02}"))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// A Tuesday.
    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 1).expect("a date")
    }

    fn read(text: &str) -> Option<Draft> {
        Draft::read(text, today())
    }

    #[test]
    fn test_a_day_and_a_time_before_the_title_are_read_in_either_order() {
        let draft = read("tomorrow 14:00-15:00 Dentist").expect("an event");
        assert_eq!(draft.date, today().succ_opt().expect("a date"));
        assert_eq!(draft.line(), "14:00-15:00 Dentist");
        assert_eq!(
            draft.preview(),
            "Wed, Dec 2 \u{00b7} 14:00-15:00 \u{00b7} Dentist"
        );
        let draft = read("9:30 fri Standup").expect("an event");
        assert_eq!(
            draft.date,
            NaiveDate::from_ymd_opt(2026, 12, 4).expect("a date")
        );
        assert_eq!(draft.line(), "09:30 Standup", "padded as the file keeps it");
    }

    #[test]
    fn test_without_a_day_or_time_it_is_today_all_day() {
        let draft = read("Lunch with Ana").expect("an event");
        assert_eq!(draft.date, today());
        assert_eq!(draft.line(), "Lunch with Ana");
        assert!(draft.preview().contains(ALL_DAY));
        assert_eq!(
            read("tue Review").map(|draft| draft.date),
            Some(today()),
            "today's weekday is today"
        );
        assert_eq!(
            read("2026-12-24 Christmas Eve").map(|draft| draft.date),
            NaiveDate::from_ymd_opt(2026, 12, 24)
        );
    }

    #[test]
    fn test_only_a_title_makes_an_event_and_a_word_that_is_no_time_is_title() {
        assert_eq!(read(""), None);
        assert_eq!(read("tomorrow 10:00"), None, "no title");
        let draft = read("25:00 Call").expect("an event");
        assert_eq!(
            draft.title, "25:00 Call",
            "no such hour, so it is the title"
        );
        assert!(rows_for(None).is_empty());
    }
}

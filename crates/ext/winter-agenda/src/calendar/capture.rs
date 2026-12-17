//! Adding an event from anywhere ("New Calendar Event"): Winter's Floating
//! Editor takes it, its first line read as a title, the lines under it as
//! its notes, and its Day and Time fields when it is, and sending adds it
//! under that day. A day or a time typed before the title
//! (`tomorrow 14:00-15:00 Dentist`) stands over the fields'.

use winter_date::{Date, Weekday};
use winter_ext_api::{Field, Host, ask_form};

use super::store::CalendarStore;

// ========================================================================
// Constants
// ========================================================================

/// What the Floating Editor taking the event is headed by.
const EDITOR_TITLE: &str = "New Calendar Event";

/// What the card is headed by when its first line had no title.
const RETRY_TITLE: &str = "New Calendar Event: the first line needs a title";

/// What the card is headed by when its Day or Time field could not be read.
const RETRY_FIELDS_TITLE: &str = "New Calendar Event: the day or the time is not one";

/// The card's fields, and what the Day field starts as.
const DAY_FIELD: &str = "Day";
const TIME_FIELD: &str = "Time";
const FIRST_DAY: &str = "today";

/// What stands between the parts of the event read back.
const PART_SEPARATOR: &str = " \u{00b7} ";

/// What an event with no time is read back as.
const ALL_DAY: &str = "All day";

/// How many days a week has, for the next of a weekday named.
const WEEK_DAYS: i64 = 7;

// ========================================================================
// Data Structures
// ========================================================================

/// When an event is, as the card's fields hold it: its day, and its time
/// (empty for all day), each as typed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct When {
    day: String,
    time: String,
}

/// An event as typed: its day, its time if any, and its title.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Draft {
    date: Date,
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
    /// `14:00-15:00`), else `day` and `time`, then the title. `None` with
    /// no title left.
    fn read(text: &str, today: Date, day: Date, time: Option<String>) -> Option<Self> {
        let read_time = time;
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
            date: date.unwrap_or(day),
            time: time.or(read_time),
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

    /// How it was read, for the notice it was added with: `Tue, Dec 1 ·
    /// 14:00-15:00 · Dentist`.
    fn preview(&self) -> String {
        [
            self.date.format("%a, %b %-d"),
            self.time.clone().unwrap_or_else(|| ALL_DAY.to_string()),
            self.title.clone(),
        ]
        .join(PART_SEPARATOR)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Ask for an event in Winter's Floating Editor, read from `today`, then
/// add it to `store`'s calendar under its day.
pub fn new_event(host: &mut dyn Host, store: CalendarStore, today: Date) {
    let when = When {
        day: FIRST_DAY.to_string(),
        time: String::new(),
    };
    ask_event(host, EDITOR_TITLE, "", when, store, today);
}

/// Open the card titled `title` on `initial`, its fields holding `when`,
/// and add the event sent; one whose first line has no title, or whose
/// fields cannot be read, opens the card again on what was sent.
fn ask_event(
    host: &mut dyn Host,
    title: &str,
    initial: &str,
    when: When,
    store: CalendarStore,
    today: Date,
) {
    let fields = vec![
        Field::text(DAY_FIELD, when.day),
        Field::text(TIME_FIELD, when.time),
    ];
    ask_form(host, title, initial, fields, move |host, text, values| {
        if text.trim().is_empty() {
            return;
        }
        let when = When {
            day: values.first().cloned().unwrap_or_default(),
            time: values.get(1).cloned().unwrap_or_default(),
        };
        let day = match when.day.trim() {
            "" => Some(today),
            typed => day_of(typed, today),
        };
        let time = match when.time.trim() {
            "" => Some(None),
            typed => time_of(typed).map(Some),
        };
        let (Some(day), Some(time)) = (day, time) else {
            return ask_event(host, RETRY_FIELDS_TITLE, &text, when, store, today);
        };
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        let Some(draft) = Draft::read(first, today, day, time) else {
            return ask_event(host, RETRY_TITLE, &text, when, store, today);
        };
        let notes: Vec<&str> = lines
            .map(str::trim_end)
            .filter(|line| !line.trim().is_empty())
            .collect();
        match store.add_event(draft.date, &draft.line(), &notes) {
            Ok(_) => host.notify(&format!("Added: {}", draft.preview())),
            Err(err) => host.notify(&format!("Failed to add the event: {err}")),
        }
    });
}

/// The day `word` names, from `today`: `today`, `tomorrow`, the next of a
/// weekday (today on that weekday), or an ISO date.
fn day_of(word: &str, today: Date) -> Option<Date> {
    let word = word.to_lowercase();
    match word.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.add_days(1),
        _ => {}
    }
    if let Some(date) = Date::parse(&word) {
        return Some(date);
    }
    let weekday = weekday_of(&word)?;
    let ahead = (i64::from(weekday.days_from_monday())
        - i64::from(today.weekday().days_from_monday()))
    .rem_euclid(WEEK_DAYS);
    today.add_days(ahead)
}

/// The weekday `word` names, in full or by its first three letters.
fn weekday_of(word: &str) -> Option<Weekday> {
    let days = [
        ("monday", Weekday::Monday),
        ("tuesday", Weekday::Tuesday),
        ("wednesday", Weekday::Wednesday),
        ("thursday", Weekday::Thursday),
        ("friday", Weekday::Friday),
        ("saturday", Weekday::Saturday),
        ("sunday", Weekday::Sunday),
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
    use std::fs;

    use winter_ext_api::testing::Recorder;

    use super::super::model::AgendaItem;
    use super::*;

    /// A Tuesday.
    fn today() -> Date {
        Date::new(2026, 12, 1).expect("a date")
    }

    fn read(text: &str) -> Option<Draft> {
        Draft::read(text, today(), today(), None)
    }

    #[test]
    fn test_a_day_and_a_time_before_the_title_are_read_in_either_order() {
        let draft = read("tomorrow 14:00-15:00 Dentist").expect("an event");
        assert_eq!(draft.date, today().add_days(1).expect("a date"));
        assert_eq!(draft.line(), "14:00-15:00 Dentist");
        assert_eq!(
            draft.preview(),
            "Wed, Dec 2 \u{00b7} 14:00-15:00 \u{00b7} Dentist"
        );
        let draft = read("9:30 fri Standup").expect("an event");
        assert_eq!(draft.date, Date::new(2026, 12, 4).expect("a date"));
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
            Date::new(2026, 12, 24)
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
    }

    #[test]
    fn test_an_event_written_in_the_card_is_added_with_its_notes() {
        let dir = std::env::temp_dir().join(format!("calendar-capture-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut host = Recorder::default().writing("tomorrow 9:30 Dentist\nBring the card\n");
        new_event(&mut host, CalendarStore::new(dir.clone(), None), today());
        let store = CalendarStore::new(dir.clone(), None);
        assert_eq!(host.texts, [(EDITOR_TITLE.to_string(), String::new())]);
        let events = store.load_agenda_for_date("2026-12-02", 2026);
        let [AgendaItem::Event(event)] = events.as_slice() else {
            panic!("one event: {events:?}");
        };
        assert_eq!(event.title, "Dentist");
        assert_eq!(event.notes, ["Bring the card"]);
        assert_eq!(
            host.said,
            ["Added: Wed, Dec 2 \u{00b7} 09:30 \u{00b7} Dentist"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_the_card_s_day_and_time_place_an_event_the_line_does_not() {
        let dir = std::env::temp_dir().join(format!("calendar-fields-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut host = Recorder::default()
            .writing("Dentist")
            .with_values(&["fri", "9:30"]);
        new_event(&mut host, CalendarStore::new(dir.clone(), None), today());
        assert_eq!(
            host.fields,
            [vec![
                Field::text(DAY_FIELD, FIRST_DAY),
                Field::text(TIME_FIELD, "")
            ]]
        );
        assert_eq!(
            host.said,
            ["Added: Fri, Dec 4 \u{00b7} 09:30 \u{00b7} Dentist"]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_day_typed_before_the_title_stands_over_the_card_s() {
        let fri = Date::new(2026, 12, 4).expect("a date");
        let draft = Draft::read("tomorrow Dentist", today(), fri, Some("09:30".into()));
        let draft = draft.expect("an event");
        assert_eq!(draft.date, today().add_days(1).expect("a date"));
        assert_eq!(draft.line(), "09:30 Dentist", "the card's time kept");
    }
}

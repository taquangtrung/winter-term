//! Store and parser for Calendar files (`<year>.md`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::gtd::GtdStore;
use crate::save::save;
use winter_date::Date;

use super::model::{AgendaItem, CalendarEvent};

// ========================================================================
// Data Structures
// ========================================================================

pub struct CalendarStore {
    base_dir: PathBuf,
    gtd_store: Option<GtdStore>,
}

// ========================================================================
// CalendarStore
// ========================================================================

impl CalendarStore {
    pub fn new(base_dir: PathBuf, gtd_store: Option<GtdStore>) -> Self {
        Self {
            base_dir,
            gtd_store,
        }
    }

    /// Loads events for a specific year from `<year>.md`.
    pub fn load_year_events(&self, year: i32) -> Vec<CalendarEvent> {
        let file_path = self.base_dir.join(format!("{year}.md"));
        if !file_path.exists() {
            return Vec::new();
        }

        let content = match fs::read_to_string(&file_path) {
            Ok(c) => c,
            Err(_) => return Vec::new(),
        };

        parse_calendar_markdown(&content, &file_path)
    }

    /// Loads the combined agenda (events + due GTD tasks) for a given date (`YYYY-MM-DD`).
    pub fn load_agenda_for_date(&self, date_str: &str, year: i32) -> Vec<AgendaItem> {
        let mut items = Vec::new();

        // 1. Calendar events
        for event in self.load_year_events(year) {
            if event.date == date_str {
                items.push(AgendaItem::Event(event));
            }
        }

        // 2. GTD tasks due on this date
        if let Some(ref gtd) = self.gtd_store {
            let tasks = gtd.load_all_tasks();
            for task in tasks {
                if let Some(ref due) = task.due
                    && due == date_str
                {
                    items.push(AgendaItem::GtdTask {
                        checked: task.checked,
                        priority: task.priority.map(|p| p.as_str().to_string()),
                        title: task.title,
                    });
                }
            }
        }

        items
    }

    /// Ensures `today`'s heading exists in `<year>.md` and returns `(file_path, line_number)`.
    pub fn ensure_today_heading(&self, today: Date) -> Result<(PathBuf, usize), std::io::Error> {
        let year = today.year();
        let file_path = self.base_dir.join(format!("{year}.md"));

        if !self.base_dir.exists() {
            fs::create_dir_all(&self.base_dir)?;
        }

        let full_heading = today.format("%A, %B %d, %Y");
        let iso_heading = today.format("%Y-%m-%d");

        let content = if file_path.exists() {
            fs::read_to_string(&file_path)?
        } else {
            format!("# {year}\n\n")
        };

        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("## ") {
                let h = rest.trim();
                if h.contains(&full_heading) || h.contains(&iso_heading) {
                    return Ok((file_path, idx + 1));
                }
            }
        }

        let mut updated = content;
        if !updated.ends_with('\n') && !updated.is_empty() {
            updated.push('\n');
        }

        let new_entry = format!("\n## {full_heading}\n- \n");
        let start_line = updated.lines().count() + 2;
        updated.push_str(&new_entry);

        save(&file_path, &updated)?;
        Ok((file_path, start_line))
    }
}

impl CalendarStore {
    /// Adds the event line `event` (`HH:MM-HH:MM Title`, `HH:MM Title`, or
    /// a title for all day), its `notes` indented under it, under `date`'s
    /// heading in `<year>.md`: in the empty `- ` a day's heading is made
    /// with, else after the day's last line, its heading made at the file's
    /// end where it has none. Returns the file and the line it went on,
    /// from one.
    pub fn add_event(
        &self,
        date: Date,
        event: &str,
        notes: &[&str],
    ) -> Result<(PathBuf, usize), std::io::Error> {
        let file_path = self.base_dir.join(format!("{}.md", date.year()));
        fs::create_dir_all(&self.base_dir)?;
        let content = match file_path.exists() {
            true => fs::read_to_string(&file_path)?,
            false => format!("# {}\n\n", date.year()),
        };
        let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
        let full_heading = date.format("%A, %B %d, %Y");
        let iso_heading = date.format("%Y-%m-%d");
        let heading = lines.iter().position(|line| {
            line.trim()
                .strip_prefix("## ")
                .is_some_and(|rest| rest.contains(&full_heading) || rest.contains(&iso_heading))
        });
        let entry = std::iter::once(format!("- {event}"))
            .chain(notes.iter().map(|note| format!("    {note}")));
        let at = match heading {
            Some(heading) => {
                let end = lines[heading + 1..]
                    .iter()
                    .position(|line| line.trim_start().starts_with("## "))
                    .map_or(lines.len(), |offset| heading + 1 + offset);
                let placeholder = (heading + 1..end).find(|at| lines[*at].trim() == "-");
                match placeholder {
                    Some(at) => {
                        lines.splice(at..=at, entry);
                        at
                    }
                    None => {
                        let mut at = end;
                        while at > heading + 1 && lines[at - 1].trim().is_empty() {
                            at -= 1;
                        }
                        lines.splice(at..at, entry);
                        at
                    }
                }
            }
            None => {
                if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("## {full_heading}"));
                let at = lines.len();
                lines.extend(entry);
                at
            }
        };
        let mut updated = lines.join("\n");
        updated.push('\n');
        save(&file_path, &updated)?;
        Ok((file_path, at + 1))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Parses calendar events from `<year>.md` content.
pub fn parse_calendar_markdown(content: &str, file_path: &Path) -> Vec<CalendarEvent> {
    let mut events: Vec<CalendarEvent> = Vec::new();
    let mut current_date: Option<String> = None;

    // Whether the lines indented under the last event are its notes: from
    // its line until one that is not indented.
    let mut in_notes = false;
    for (index, line) in content.lines().enumerate() {
        let line_num = index + 1;
        let trimmed = line.trim();
        let indented = line.starts_with([' ', '\t']) && !trimmed.is_empty();
        if in_notes
            && indented
            && let Some(event) = events.last_mut()
        {
            event.notes.push(trimmed.to_string());
            continue;
        }
        in_notes = false;

        if let Some(stripped) = trimmed.strip_prefix("## ") {
            // E.g. "## 2026-11-02" or "## Saturday, August 08, 2026"
            let heading = stripped.trim();
            current_date = parse_date_heading(heading);
        } else if let Some(stripped) = trimmed.strip_prefix("- ")
            && let Some(ref date) = current_date
            && let Some(event) = parse_event_line(stripped, date, file_path, line_num)
        {
            events.push(event);
            in_notes = true;
        }
    }

    events
}

fn parse_date_heading(heading: &str) -> Option<String> {
    // Check if heading contains a direct ISO date: "YYYY-MM-DD"
    for word in heading.split_whitespace() {
        let cleaned = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if cleaned.len() == 10
            && cleaned.chars().nth(4) == Some('-')
            && cleaned.chars().nth(7) == Some('-')
        {
            return Some(cleaned.to_string());
        }
    }

    // Try parsing "Month dd, yyyy"
    let comma_parts: Vec<&str> = heading.split(',').collect();
    if comma_parts.len() >= 2 {
        let date_part = comma_parts[1..].join(",").trim().to_string();
        if let Some(parsed) = long_date(&date_part) {
            return Some(parsed.to_string());
        }
    }

    None
}

fn parse_event_line(
    text: &str,
    date: &str,
    file_path: &Path,
    line_num: usize,
) -> Option<CalendarEvent> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Check for "HH:MM-HH:MM Title"
    if trimmed.len() > 11
        && trimmed.chars().nth(5) == Some('-')
        && trimmed.chars().nth(2) == Some(':')
    {
        let start = trimmed[..5].to_string();
        let end = trimmed[6..11].to_string();
        let title = trimmed[11..].trim().to_string();
        return Some(CalendarEvent {
            date: date.to_string(),
            end_time: Some(end),
            file_path: file_path.to_path_buf(),
            line_number: line_num,
            notes: Vec::new(),
            start_time: Some(start),
            title,
        });
    }

    // Check for "HH:MM Title"
    if trimmed.len() > 5 && trimmed.chars().nth(2) == Some(':') {
        let start = trimmed[..5].to_string();
        let title = trimmed[5..].trim().to_string();
        return Some(CalendarEvent {
            date: date.to_string(),
            end_time: None,
            file_path: file_path.to_path_buf(),
            line_number: line_num,
            notes: Vec::new(),
            start_time: Some(start),
            title,
        });
    }

    // All day event
    Some(CalendarEvent {
        date: date.to_string(),
        end_time: None,
        file_path: file_path.to_path_buf(),
        line_number: line_num,
        notes: Vec::new(),
        start_time: None,
        title: trimmed.to_string(),
    })
}

/// The day `text` writes as `December 13, 2026`, the month in full or by
/// its first three letters.
fn long_date(text: &str) -> Option<Date> {
    let (month_and_day, year) = text.split_once(',')?;
    let (month, day) = month_and_day.trim().split_once(' ')?;
    let month = winter_date::month_named(month)?;
    Date::new(year.trim().parse().ok()?, month, day.trim().parse().ok()?)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_event_goes_under_its_day_and_a_missing_day_is_made() {
        let dir = std::env::temp_dir().join(format!("calendar-add-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");
        let file = dir.join("2026.md");
        fs::write(
            &file,
            "# 2026\n\n## Tuesday, December 01, 2026\n- 09:00 Standup\n\n## 2026-12-02\n- \n",
        )
        .expect("write");
        let store = CalendarStore::new(dir.clone(), None);
        let day = |d| Date::new(2026, 12, d).expect("a date");

        assert_eq!(
            store.add_event(day(1), "14:00 Review", &[]).expect("add"),
            (file.clone(), 5)
        );
        store
            .add_event(day(2), "Lunch", &["Bring the menu"])
            .expect("add");
        store
            .add_event(day(3), "10:00-11:00 Dentist", &[])
            .expect("add");

        let content = fs::read_to_string(&file).expect("read");
        assert_eq!(
            content,
            "# 2026\n\n## Tuesday, December 01, 2026\n- 09:00 Standup\n- 14:00 Review\n\n\
             ## 2026-12-02\n- Lunch\n    Bring the menu\n\n\
             ## Thursday, December 03, 2026\n- 10:00-11:00 Dentist\n",
            "after the day's last event, in its empty line, and under a new day"
        );
        let events = parse_calendar_markdown(&content, &file);
        let titles: Vec<&str> = events.iter().map(|event| event.title.as_str()).collect();
        assert_eq!(titles, ["Standup", "Review", "Lunch", "Dentist"]);
        assert_eq!(events[2].notes, ["Bring the menu"], "its notes, no event");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_parse_calendar_events() {
        let content = "# 2026\n\n## Monday, November 02, 2026\n- 09:00-09:30 Team Standup\n- 14:00 Dentist\n- All day note\n";
        let events = parse_calendar_markdown(content, Path::new("2026.md"));
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].title, "Team Standup");
        assert_eq!(events[0].start_time.as_deref(), Some("09:00"));
        assert_eq!(events[0].end_time.as_deref(), Some("09:30"));
        assert_eq!(events[1].title, "Dentist");
        assert_eq!(events[2].title, "All day note");
    }

    #[test]
    fn test_ensure_today_heading_creates_or_finds_heading() {
        let temp_dir = std::env::temp_dir().join(format!("cal-today-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        let store = CalendarStore::new(temp_dir.clone(), None);

        let today = Date::new(2026, 11, 2).expect("a date");
        let (path, line) = store.ensure_today_heading(today).expect("ensure heading");
        assert!(path.exists());
        assert!(line >= 1);

        let content = fs::read_to_string(&path).expect("read calendar");
        assert!(content.contains("## Monday, November 02, 2026"));

        // Calling again should return the existing heading line
        let (path2, line2) = store
            .ensure_today_heading(today)
            .expect("ensure heading again");
        assert_eq!(path, path2);
        assert_eq!(line, line2);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

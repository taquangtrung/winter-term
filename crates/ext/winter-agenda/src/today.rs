//! Today: what the day holds in one list, the tasks past their due date
//! first, then the day's events by their time, then the tasks due today.
//! Each row opens where it is written. Nothing is read until the list is
//! first drawn, and `r` reads it again.

use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use winter_ext_api::{HeaderItem, Host, Line, Styled, Tone, View, ViewHeader, ViewKey};

use crate::calendar::CalendarStore;
use crate::gtd::page::{ListPage, badge, span};
use crate::gtd::selection::{SelectionState, list_keys};
use crate::gtd::{GtdStore, GtdTask};

// ========================================================================
// Constants
// ========================================================================

/// What the list says when the day holds nothing.
const NOTHING: &str = "Nothing overdue, no events, and nothing due today.";

/// Rows above the first item when drawn as lines: the title.
const HEADER_ROWS: usize = 1;

// ========================================================================
// Data Structures
// ========================================================================

/// One thing the day holds, and where it is written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodayItem {
    pub kind: TodayKind,
    pub line: usize,
    pub path: PathBuf,
    pub title: String,
}

/// What a [`TodayItem`] is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TodayKind {
    /// An event of the day, at its time when it has one.
    Event(Option<String>),
    /// An open task due on an earlier day, by that day and its priority.
    Overdue(OverdueTask),
    /// An open task due today, by its priority.
    Due(Option<String>),
}

/// When an overdue task was due, and its priority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverdueTask {
    pub due: String,
    pub priority: Option<String>,
}

/// The Today list.
pub struct TodayView {
    calendar: CalendarStore,
    items: Vec<TodayItem>,
    loaded: bool,
    selection: SelectionState,
    tasks: GtdStore,
    today: NaiveDate,
}

// ========================================================================
// TodayView
// ========================================================================

impl TodayView {
    /// The keys the view answers, each an action it does.
    pub fn keys() -> Vec<ViewKey> {
        let mut keys = list_keys("Open where it is written");
        keys.extend(crate::places::keys());
        keys
    }

    /// Today's list for `today`, of the events `calendar` keeps and the
    /// tasks `tasks` keeps, read once it is first drawn.
    pub fn new(calendar: CalendarStore, tasks: GtdStore, today: NaiveDate) -> Self {
        Self {
            calendar,
            items: Vec::new(),
            loaded: false,
            selection: SelectionState::new(),
            tasks,
            today,
        }
    }

    /// Reads the day again, as of today.
    fn reload(&mut self) {
        self.today = crate::today();
        self.items = items_of(
            &self.calendar.load_year_events(self.today.year()),
            &self.tasks.load_all_tasks(),
            self.today,
        );
        self.loaded = true;
        self.selection.clamp(self.items.len());
    }

    /// Reads the day the first time the list is drawn.
    fn load(&mut self) {
        if !self.loaded {
            self.reload();
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `today` holds of `events` and `tasks`: the open tasks past their
/// due date, oldest first, then the day's events, the timed ones by their
/// time after the day-long ones, then the open tasks due today.
fn items_of(
    events: &[crate::calendar::CalendarEvent],
    tasks: &[GtdTask],
    today: NaiveDate,
) -> Vec<TodayItem> {
    let day = today.format("%Y-%m-%d").to_string();
    let open = || {
        tasks
            .iter()
            .filter(|task| !task.checked && !task.keyword.is_closed())
    };
    let task_item = |task: &GtdTask, kind| TodayItem {
        kind,
        line: task.line_number,
        path: task.file_path.clone(),
        title: task.title.clone(),
    };
    let priority = |task: &GtdTask| task.priority.map(|p| p.as_str().to_string());
    let mut overdue: Vec<&GtdTask> = open()
        .filter(|task| task.due.as_ref().is_some_and(|due| *due < day))
        .collect();
    overdue.sort_by(|a, b| a.due.cmp(&b.due));
    let mut todays: Vec<&crate::calendar::CalendarEvent> =
        events.iter().filter(|event| event.date == day).collect();
    todays.sort_by(|a, b| a.start_time.cmp(&b.start_time));
    let mut items: Vec<TodayItem> = overdue
        .into_iter()
        .map(|task| {
            let kind = TodayKind::Overdue(OverdueTask {
                due: task.due.clone().unwrap_or_default(),
                priority: priority(task),
            });
            task_item(task, kind)
        })
        .collect();
    items.extend(todays.into_iter().map(|event| {
        let time = match (&event.start_time, &event.end_time) {
            (Some(start), Some(end)) => Some(format!("{start} to {end}")),
            (Some(start), None) => Some(start.clone()),
            _ => None,
        };
        TodayItem {
            kind: TodayKind::Event(time),
            line: event.line_number,
            path: event.file_path.clone(),
            title: event.title.clone(),
        }
    }));
    items.extend(
        open()
            .filter(|task| task.due.as_deref() == Some(day.as_str()))
            .map(|task| task_item(task, TodayKind::Due(priority(task)))),
    );
    items
}

/// The row an item is drawn as on the page.
fn row_of(item: &TodayItem) -> String {
    let lead = match &item.kind {
        TodayKind::Overdue(overdue) => {
            let mut lead = badge("error", "Overdue");
            lead.push_str(&span("muted", &overdue.due));
            if let Some(priority) = &overdue.priority {
                lead.push_str(&badge("warning", &format!("#{priority}")));
            }
            lead
        }
        TodayKind::Event(time) => badge("info", time.as_deref().unwrap_or("All day")),
        TodayKind::Due(priority) => {
            let mut lead = badge("accent", "Due");
            if let Some(priority) = priority {
                lead.push_str(&badge("warning", &format!("#{priority}")));
            }
            lead
        }
    };
    lead + &span("main", &item.title)
}

// ========================================================================
// View Implementation
// ========================================================================

impl View for TodayView {
    fn render(&mut self, rows: usize, _columns: usize) -> Vec<Line> {
        self.load();
        let mut lines = vec![vec![Styled::new(
            Tone::Heading,
            self.today.format(" Today, %A, %B %-d").to_string(),
        )]];
        self.selection.fit(rows.saturating_sub(HEADER_ROWS).max(1));
        if self.items.is_empty() {
            lines.push(vec![Styled::new(Tone::Dim, format!("   {NOTHING}"))]);
        }
        let shown = self.items.iter().enumerate().skip(self.selection.scroll);
        for (at, item) in shown.take(self.selection.window) {
            let pointer = if at == self.selection.selected {
                " ▶ "
            } else {
                "   "
            };
            let (tone, lead) = match &item.kind {
                TodayKind::Overdue(overdue) => (Tone::Error, format!("overdue {} ", overdue.due)),
                TodayKind::Event(time) => (
                    Tone::Info,
                    format!("{} ", time.as_deref().unwrap_or("all day")),
                ),
                TodayKind::Due(_) => (Tone::Accent, "due ".to_string()),
            };
            lines.push(vec![
                Styled::new(Tone::Accent, pointer),
                Styled::new(tone, lead),
                Styled::new(Tone::Normal, item.title.clone()),
            ]);
        }
        lines
    }

    fn page(&mut self) -> Option<String> {
        self.load();
        let page = ListPage::new().rows(&self.items, self.selection.selected, NOTHING, row_of);
        Some(page.finish())
    }

    fn header(&mut self) -> Option<ViewHeader> {
        let date = self.today.format("%A, %B %-d, %Y").to_string();
        let path = crate::places::path(crate::places::TODAY_VIEW);
        Some(ViewHeader::new(
            path,
            vec![HeaderItem::label(date, Tone::Dim)],
            Vec::new(),
        ))
    }

    fn on_action(&mut self, host: &mut dyn Host, action: &str) {
        crate::learn_offset(host);
        if crate::places::go(host, action) {
            return;
        }
        match action {
            "down" => self.selection.move_down(self.items.len()),
            "up" => self.selection.move_up(),
            "open" => {
                if let Some(item) = self.items.get(self.selection.selected) {
                    host.open_file(&item.path, Some(item.line));
                }
            }
            "reload" => self.reload(),
            _ => {}
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::calendar::store::parse_calendar_markdown;
    use crate::gtd::parser::parse_tasks;

    #[test]
    fn test_the_day_lists_overdue_tasks_then_its_events_by_time_then_what_is_due() {
        let events = parse_calendar_markdown(
            "## 2026-11-29\n- 14:00 Review\n- Pay rent\n- 09:00 Standup\n## 2026-11-30\n- Later\n",
            Path::new("2026.md"),
        );
        let tasks = parse_tasks(
            "- [ ] TODO Old one\n    + Due: 2026-11-20\n\
             - [ ] NEXT [#A] Submit\n    + Due: 2026-11-29\n\
             - [x] DONE Finished\n    + Due: 2026-11-01\n\
             - [ ] TODO Older one\n    + Due: 2026-11-02\n",
            Path::new("Inbox.md"),
            None,
        );
        let today = NaiveDate::from_ymd_opt(2026, 11, 29).expect("a date");
        let titles: Vec<String> = items_of(&events, &tasks, today)
            .into_iter()
            .map(|item| item.title)
            .collect();
        assert_eq!(
            titles,
            [
                "Older one",
                "Old one",
                "Pay rent",
                "Standup",
                "Review",
                "Submit"
            ],
            "done tasks and other days left out"
        );
    }
}

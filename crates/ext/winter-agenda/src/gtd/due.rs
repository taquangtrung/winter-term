//! The tasks due soon, as the status bar segment counts them: the open
//! tasks due within the next few days (the `due-days` setting, today's
//! among them), and those already overdue.

use chrono::{Duration, NaiveDate};
use winter_ext_api::Status;

use super::model::GtdTask;
use super::store::GtdStore;

// ========================================================================
// Constants
// ========================================================================

/// How many days ahead, today included, a task counts as due soon, unless
/// the settings say otherwise, and the fewest and most they may say.
pub const DEFAULT_DUE_DAYS: i64 = 3;
pub const MIN_DUE_DAYS: i64 = 1;
pub const MAX_DUE_DAYS: i64 = 31;

/// How a task's due date is written.
const DUE_FORMAT: &str = "%Y-%m-%d";

/// How the tooltip writes a day.
const DAY_FORMAT: &str = "%a %-d %b";

// ========================================================================
// Functions
// ========================================================================

/// The open tasks of `tasks` due before the `days` days from `today` are
/// over, overdue ones included, each with its due day, soonest first;
/// those archived by `store` are left out.
pub fn due_soon<'a>(
    tasks: &'a [GtdTask],
    store: &GtdStore,
    today: NaiveDate,
    days: i64,
) -> Vec<(&'a GtdTask, NaiveDate)> {
    let last = today + Duration::days(days - 1);
    let mut soon: Vec<(&GtdTask, NaiveDate)> = tasks
        .iter()
        .filter(|task| !task.keyword.is_closed() && !store.is_archived(task))
        .filter_map(|task| {
            let due = NaiveDate::parse_from_str(task.due.as_deref()?, DUE_FORMAT).ok()?;
            (due <= last).then_some((task, due))
        })
        .collect();
    soon.sort_by_key(|(_, due)| *due);
    soon
}

/// What the segment says of `soon`, the tasks due in the `days` days from
/// `today`: their count, and in its tooltip each with its day, the overdue
/// marked; `None` for none, so the segment hides.
pub fn due_status(soon: &[(&GtdTask, NaiveDate)], today: NaiveDate, days: i64) -> Option<Status> {
    if soon.is_empty() {
        return None;
    }
    let count = soon.len();
    let overdue = soon.iter().filter(|(_, due)| *due < today).count();
    let tasks = match count {
        1 => "1 GTD task".to_string(),
        n => format!("{n} GTD tasks"),
    };
    let mut tooltip = match days {
        1 => format!("{tasks} due today"),
        n => format!("{tasks} due in the next {n} days"),
    };
    if overdue > 0 {
        tooltip.push_str(&format!(", {overdue} overdue"));
    }
    for (task, due) in soon {
        let when = match *due < today {
            true => format!("overdue since {}", due.format(DAY_FORMAT)),
            false => due.format(DAY_FORMAT).to_string(),
        };
        tooltip.push_str(&format!("\n{}: {when}", task.title));
    }
    let status = Status::new(format!("{count} due"))
        .with_short(count.to_string())
        .with_tooltip(tooltip);
    Some(status)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::model::GtdKeyword;
    use super::*;

    fn task(title: &str, keyword: GtdKeyword, due: Option<&str>, file: &str) -> GtdTask {
        GtdTask {
            checked: keyword.is_closed(),
            contexts: Vec::new(),
            created: None,
            details: Vec::new(),
            due: due.map(str::to_string),
            file_path: PathBuf::from(file),
            keyword,
            line_number: 1,
            priority: None,
            project: None,
            subtasks: Vec::new(),
            title: title.to_string(),
        }
    }

    #[test]
    fn test_only_open_tasks_due_within_three_days_or_overdue_count() {
        let store = GtdStore::new(PathBuf::from("/gtd"));
        let today = NaiveDate::from_ymd_opt(2026, 12, 4).expect("a day");
        let tasks = [
            task(
                "Today",
                GtdKeyword::Next,
                Some("2026-12-04"),
                "/gtd/Inbox.md",
            ),
            task(
                "Last day in",
                GtdKeyword::Todo,
                Some("2026-12-06"),
                "/gtd/Inbox.md",
            ),
            task(
                "Too far",
                GtdKeyword::Todo,
                Some("2026-12-07"),
                "/gtd/Inbox.md",
            ),
            task(
                "Late",
                GtdKeyword::Waiting,
                Some("2026-12-01"),
                "/gtd/Inbox.md",
            ),
            task(
                "Done",
                GtdKeyword::Done,
                Some("2026-12-04"),
                "/gtd/Inbox.md",
            ),
            task("No date", GtdKeyword::Todo, None, "/gtd/Inbox.md"),
            task(
                "Put away",
                GtdKeyword::Todo,
                Some("2026-12-04"),
                "/gtd/Archive/Old.md",
            ),
        ];
        let soon = due_soon(&tasks, &store, today, DEFAULT_DUE_DAYS);
        let titles: Vec<&str> = soon.iter().map(|(task, _)| task.title.as_str()).collect();
        assert_eq!(titles, ["Late", "Today", "Last day in"], "soonest first");

        let status = due_status(&soon, today, DEFAULT_DUE_DAYS).expect("something due");
        assert_eq!(status.text, "3 due");
        let tooltip = status.tooltip.expect("a tooltip");
        assert!(tooltip.starts_with("3 GTD tasks due in the next 3 days, 1 overdue"));
        assert!(
            tooltip.contains("Late: overdue since Tue 1 Dec"),
            "{tooltip}"
        );
        assert_eq!(
            due_status(&[], today, DEFAULT_DUE_DAYS),
            None,
            "nothing due: hidden"
        );
        let week = due_soon(&tasks, &store, today, 7);
        assert_eq!(
            week.len(),
            4,
            "a week reaches the one too far for three days"
        );
        let tooltip = due_status(&week, today, 7).and_then(|status| status.tooltip);
        assert!(tooltip.is_some_and(|said| said.starts_with("4 GTD tasks due in the next 7 days")));
    }
}

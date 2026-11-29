//! Agenda in Winter, as an extension shipped with it: a calendar of the
//! events kept in a Markdown file a year, shown a week to a year at a time,
//! and the tasks kept in Markdown files, sorted into the Getting Things Done
//! lists. Each day of the calendar lists the tasks due on it.
//!
//! - [`calendar`]: the events, and the calendar view.
//! - [`gtd`]: the tasks, and their lists' view.
//! - [`today`]: what the day holds, overdue tasks to what is due.
//!
//! The folders are the `calendar` and `gtd` settings of the `agenda`
//! block of `settings.kdl`.

pub mod calendar;
pub mod gtd;
pub mod today;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate};
use winter_ext_api::{Event, Extension, Host, Icon, Registry, SettingValue};

use self::calendar::{CalendarStore, CalendarView};
use self::gtd::{GtdStore, GtdView};
use self::today::TodayView;

// ========================================================================
// Constants
// ========================================================================

/// The extension's id.
const ID: &str = "agenda";

/// The views' names among the extension's, what their tabs are called, and
/// their icons.
const CALENDAR_VIEW: &str = "calendar";
const CALENDAR_TITLE: &str = "Calendar";
const CALENDAR_ICON: &str = "symbols/calendar";
const GTD_VIEW: &str = "gtd";
const GTD_TITLE: &str = "GTD Tasks";
const GTD_ICON: &str = "symbols/checklist";
const TODAY_VIEW: &str = "today";
const TODAY_TITLE: &str = "Today";

/// The settings naming the folders of the events and of the tasks, and
/// where they are when `settings.kdl` leaves them out.
const CALENDAR_SETTING: &str = "calendar";
const DEFAULT_CALENDAR_DIR: &str = "~/Notes/Calendar";
const GTD_SETTING: &str = "gtd";
const DEFAULT_GTD_DIR: &str = "~/Notes/GTD";

/// What a path written with it starts at the home directory.
const HOME_MARK: &str = "~";

/// The variable a component finds the home directory in.
const HOME_VARIABLE: &str = "HOME";

/// The folders the settings name.
static DIRS: Mutex<Dirs> = Mutex::new(Dirs {
    calendar: String::new(),
    gtd: String::new(),
});

/// How far the local time is ahead of UTC, in seconds, as Winter last said.
static UTC_OFFSET: AtomicI32 = AtomicI32::new(0);

// ========================================================================
// Data Structures
// ========================================================================

/// The extension.
pub struct Agenda;

#[cfg(feature = "wasm")]
winter_ext_guest::export!(Agenda);

/// The folders the settings name, empty before Winter tells them.
struct Dirs {
    calendar: String,
    gtd: String,
}

// ========================================================================
// Agenda
// ========================================================================

impl Extension for Agenda {
    fn id(&self) -> &'static str {
        ID
    }

    fn activate(&self, registry: &mut Registry) {
        registry.setting(
            CALENDAR_SETTING,
            SettingValue::Text(DEFAULT_CALENDAR_DIR.to_string()),
            "The folder the year files of events are kept in, under ~/Notes",
        );
        registry.setting(
            GTD_SETTING,
            SettingValue::Text(DEFAULT_GTD_DIR.to_string()),
            "The folder the GTD task files are kept in, under ~/Notes",
        );
        let calendar_icon = || Icon::Named(CALENDAR_ICON.to_string());
        let gtd_icon = || Icon::Named(GTD_ICON.to_string());
        registry.command_with_icon(
            "calendar.open",
            "Agenda: Calendar",
            calendar_icon(),
            |host| {
                learn_offset(host);
                host.open_view(CALENDAR_VIEW);
            },
        );
        registry.command(
            "calendar.edit_today",
            "Agenda: Edit Today's Events",
            edit_today,
        );
        registry.command_with_icon("gtd.open", "Agenda: GTD Tasks", gtd_icon(), |host| {
            host.open_view(GTD_VIEW);
        });
        registry.command("gtd.open_inbox", "Agenda: Open GTD Inbox", open_inbox);
        registry.command("gtd.new_task", "Agenda: New GTD Task", |host| {
            gtd::capture::new_task(host, gtd_dir());
        });
        registry.command(
            "gtd.archive_done",
            "Agenda: Archive Done GTD Tasks",
            archive,
        );
        registry.view_with_icon(
            CALENDAR_VIEW,
            CALENDAR_TITLE,
            CalendarView::keys(),
            calendar_icon(),
            || Box::new(CalendarView::new(calendar_store(), today())),
        );
        registry.view_with_icon(GTD_VIEW, GTD_TITLE, GtdView::keys(), gtd_icon(), || {
            Box::new(GtdView::new(gtd_dir()))
        });
        registry.command_with_icon("today.open", "Agenda: Today", calendar_icon(), |host| {
            learn_offset(host);
            host.open_view(TODAY_VIEW);
        });
        registry.view_with_icon(
            TODAY_VIEW,
            TODAY_TITLE,
            TodayView::keys(),
            calendar_icon(),
            || {
                let calendar = {
                    let dirs = DIRS.lock().unwrap_or_else(PoisonError::into_inner);
                    dir(&dirs.calendar, DEFAULT_CALENDAR_DIR)
                };
                Box::new(TodayView::new(
                    CalendarStore::new(calendar, None),
                    GtdStore::new(gtd_dir()),
                    today(),
                ))
            },
        );
        registry.on_event(hear);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Take the folders the settings name, and the time zone whenever a view
/// is shown again.
fn hear(host: &mut dyn Host, event: &Event) {
    match event {
        Event::Configured(settings) => {
            let named = |name, default| settings.text(name).unwrap_or(default).to_string();
            *DIRS.lock().unwrap_or_else(PoisonError::into_inner) = Dirs {
                calendar: named(CALENDAR_SETTING, DEFAULT_CALENDAR_DIR),
                gtd: named(GTD_SETTING, DEFAULT_GTD_DIR),
            };
            learn_offset(host);
        }
        Event::Shown => learn_offset(host),
        _ => {}
    }
}

/// The folder a setting names, `default` before Winter tells it.
fn dir(named: &str, default: &str) -> PathBuf {
    expand_home(if named.is_empty() { default } else { named })
}

/// The folder the tasks are kept in.
fn gtd_dir() -> PathBuf {
    let dirs = DIRS.lock().unwrap_or_else(PoisonError::into_inner);
    dir(&dirs.gtd, DEFAULT_GTD_DIR)
}

/// The events, and the tasks due, as the settings name their folders.
fn calendar_store() -> CalendarStore {
    let events = {
        let dirs = DIRS.lock().unwrap_or_else(PoisonError::into_inner);
        dir(&dirs.calendar, DEFAULT_CALENDAR_DIR)
    };
    CalendarStore::new(events, Some(GtdStore::new(gtd_dir())))
}

/// Ask Winter how far the local time is from UTC now, which a component
/// cannot tell alone.
fn learn_offset(host: &dyn Host) {
    UTC_OFFSET.store(host.utc_offset(now()), Ordering::Relaxed);
}

/// Today, by the local clock.
fn today() -> NaiveDate {
    local_date(now(), UTC_OFFSET.load(Ordering::Relaxed))
}

/// The date `offset` seconds ahead of UTC at `at`, seconds since 1970.
fn local_date(at: i64, offset: i32) -> NaiveDate {
    DateTime::from_timestamp(at + i64::from(offset), 0)
        .unwrap_or_default()
        .date_naive()
}

/// Seconds since 1970, in UTC.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// `Agenda: Edit Today's Events`: open this year's file at today's heading,
/// adding it if it is not there.
fn edit_today(host: &mut dyn Host) {
    learn_offset(host);
    match calendar_store().ensure_today_heading(today()) {
        Ok((path, line)) => host.open_file(&path, Some(line)),
        Err(err) => host.notify(&format!("Failed to open today's events: {err}")),
    }
}

/// `Agenda: Open GTD Inbox`: open the inbox, made if missing.
fn open_inbox(host: &mut dyn Host) {
    match GtdStore::new(gtd_dir()).ensure_inbox_file() {
        Ok((path, line)) => host.open_file(&path, Some(line)),
        Err(err) => host.notify(&format!("Failed to open the inbox: {err}")),
    }
}

/// `Agenda: Archive Done GTD Tasks`: sweep what is done into the archive.
fn archive(host: &mut dyn Host) {
    match GtdStore::new(gtd_dir()).archive_completed_tasks() {
        Ok(count) => host.notify(&format!("Archived {count} done tasks")),
        Err(err) => host.notify(&format!("Failed to archive tasks: {err}")),
    }
}

/// `path` with a leading `~` read as the home directory, which Winter tells
/// a component in `HOME`.
fn expand_home(path: &str) -> PathBuf {
    let home = std::env::var(HOME_VARIABLE).ok();
    expand_home_in(path, home.as_deref())
}

/// `path` with a leading `~` read as `home`, left as it is without one.
fn expand_home_in(path: &str, home: Option<&str>) -> PathBuf {
    let rest = match path.strip_prefix(HOME_MARK) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => rest.trim_start_matches('/'),
        _ => return PathBuf::from(path),
    };
    match home {
        Some(home) => Path::new(home).join(rest),
        None => PathBuf::from(path),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_only_a_leading_tilde_names_the_home_directory() {
        let home = Some("/home/alice");
        assert_eq!(
            expand_home_in("~/Notes/GTD", home),
            PathBuf::from("/home/alice/Notes/GTD")
        );
        assert_eq!(expand_home_in("~", home), PathBuf::from("/home/alice"));
        assert_eq!(expand_home_in("~bob/x", home), PathBuf::from("~bob/x"));
        assert_eq!(expand_home_in("/srv/gtd", home), PathBuf::from("/srv/gtd"));
    }

    #[test]
    fn test_today_is_the_local_date_not_the_utc_one() {
        // 2026-11-28 20:00 UTC is already the 29th seven hours east.
        let at = 1_795_896_000;
        let date = |day| NaiveDate::from_ymd_opt(2026, 11, day).expect("a date");
        assert_eq!(local_date(at, 0), date(28));
        assert_eq!(local_date(at, 7 * 3600), date(29));
    }

    #[test]
    fn test_every_command_is_titled_under_the_extension_s_name() {
        let registry = Registry::activate_all([&Agenda as &dyn Extension]);
        let package = include_str!("../package.kdl");
        for command in registry.commands() {
            assert!(command.title.starts_with("Agenda: "), "{}", command.id);
            let listed = format!("\"{}\" title=\"{}\"", command.id, command.title);
            assert!(
                package.contains(&listed),
                "package.kdl lists {}",
                command.id
            );
        }
        assert_eq!(registry.views().len(), 3);
    }
}

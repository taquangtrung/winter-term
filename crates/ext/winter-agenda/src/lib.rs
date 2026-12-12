//! Agenda in Winter, as an extension shipped with it: a calendar of the
//! events kept in a Markdown file a year, shown a week to a year at a time,
//! and the tasks kept in Markdown files, sorted into the Getting Things Done
//! lists. Each day of the calendar lists the tasks due on it.
//!
//! - [`calendar`]: the events, and the calendar view.
//! - [`gtd`]: the tasks, and their lists' view.
//! - [`today`](mod@today): what the day holds, overdue tasks to what is due.
//! - [`places`]: the path each view's header starts with, to go to another.
//!
//! Both are kept in one folder the user chooses, which Winter asks for the
//! first time Agenda is used and keeps as the `folder` setting of the
//! `agenda` block of `settings.darl`: the events in its `Calendar` folder,
//! the tasks in its `GTD` folder.

pub mod calendar;
pub mod gtd;
pub mod places;
pub mod today;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDate};
use winter_ext_api::{Event, Extension, Host, Icon, Registry, SettingValue};

use self::calendar::{CalendarStore, CalendarView};
use self::gtd::{GtdStore, GtdView};
use self::places::{CALENDAR_TITLE, CALENDAR_VIEW, GTD_TITLE, GTD_VIEW, TODAY_TITLE, TODAY_VIEW};
use self::today::TodayView;

// ========================================================================
// Constants
// ========================================================================

/// The extension's id.
const ID: &str = "agenda";

/// The views' icons.
const CALENDAR_ICON: &str = "tabs/calendar";
const GTD_ICON: &str = "tabs/todo";
const TODAY_ICON: &str = "tabs/today";

/// The status bar segment counting the GTD tasks due soon, and the timer
/// that has it count again as a day ends, both by that name.
const DUE_SEGMENT: &str = "gtd.due";

/// The seconds in a day.
const DAY_SECONDS: i64 = 86_400;

/// The setting naming the folder Agenda keeps its files in, and the
/// folders of the events and of the tasks inside it.
const FOLDER_SETTING: &str = "folder";

/// The setting of how many days ahead, today included, the status bar counts
/// the GTD tasks due.
const DUE_DAYS_SETTING: &str = "due-days";
const CALENDAR_DIR: &str = "Calendar";
const GTD_DIR: &str = "GTD";

/// The variable a component finds its own directory in, where its files go
/// while no folder is chosen: Winter asks for one before any command runs,
/// so only a host that does not ask leaves it so.
const DATA_DIR_VARIABLE: &str = "WINTER_DATA_DIR";

/// What a path written with it starts at the home directory.
const HOME_MARK: &str = "~";

/// The variable a component finds the home directory in.
const HOME_VARIABLE: &str = "HOME";

/// The folder the settings name, empty before Winter tells it.
static FOLDER: Mutex<String> = Mutex::new(String::new());

/// How far the local time is ahead of UTC, in seconds, as Winter last said.
static UTC_OFFSET: AtomicI32 = AtomicI32::new(0);

/// How many days ahead the status bar counts the GTD tasks due, as the
/// settings say.
static DUE_DAYS: AtomicI64 = AtomicI64::new(gtd::due::DEFAULT_DUE_DAYS);

/// Whether the status bar has counted the tasks due yet: until it has, a
/// change to the settings reads nothing.
static COUNTED: AtomicBool = AtomicBool::new(false);

// ========================================================================
// Data Structures
// ========================================================================

/// The extension.
pub struct Agenda;

#[cfg(feature = "wasm")]
winter_ext_guest::export!(Agenda);

// ========================================================================
// Agenda
// ========================================================================

impl Extension for Agenda {
    fn id(&self) -> &'static str {
        ID
    }

    fn activate(&self, registry: &mut Registry) {
        registry.setting(
            FOLDER_SETTING,
            SettingValue::Text(String::new()),
            "The folder the events (in Calendar) and the GTD tasks (in GTD) are kept in",
        );
        registry.setting(
            DUE_DAYS_SETTING,
            SettingValue::Number(gtd::due::DEFAULT_DUE_DAYS),
            "How many days ahead, today included, the status bar counts the GTD tasks due",
        );
        let calendar_icon = || Icon::Named(CALENDAR_ICON.to_string());
        let gtd_icon = || Icon::Named(GTD_ICON.to_string());
        let today_icon = || Icon::Named(TODAY_ICON.to_string());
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
        registry.command("calendar.new_event", "Agenda: New Calendar Event", |host| {
            learn_offset(host);
            calendar::capture::new_event(host, calendar_store(), today());
        });
        registry.command_with_icon("gtd.open", "Agenda: GTD Tasks", gtd_icon(), |host| {
            host.open_view(GTD_VIEW);
        });
        registry.command("gtd.open_inbox", "Agenda: Open GTD Inbox", open_inbox);
        registry.command("gtd.new_task", "Agenda: New GTD Task", |host| {
            gtd::capture::new_task(host, gtd_dir());
        });
        registry.command("gtd.new_project", "Agenda: New GTD Project", |host| {
            gtd::capture::new_project(host, gtd_dir());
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
        registry.command_with_icon("today.open", "Agenda: Today", today_icon(), |host| {
            learn_offset(host);
            host.open_view(TODAY_VIEW);
        });
        registry.view_with_icon(
            TODAY_VIEW,
            TODAY_TITLE,
            TodayView::keys(),
            today_icon(),
            || {
                Box::new(TodayView::new(
                    CalendarStore::new(calendar_dir(), None),
                    GtdStore::new(gtd_dir()),
                    today(),
                ))
            },
        );
        registry.status_segment_with_icon(DUE_SEGMENT, gtd_icon());
        registry.on_event(hear);
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Take the folder the settings name, watching its tasks for the segment
/// counting those due soon, and the time zone whenever a view or the
/// segment is shown again; count again as the tasks or the day change, and
/// open Today from the segment.
fn hear(host: &mut dyn Host, event: &Event) {
    match event {
        Event::Configured(settings) => {
            let named = settings
                .text(FOLDER_SETTING)
                .unwrap_or_default()
                .to_string();
            let before = std::mem::replace(
                &mut *FOLDER.lock().unwrap_or_else(PoisonError::into_inner),
                named.clone(),
            );
            let days = settings
                .number(DUE_DAYS_SETTING)
                .unwrap_or(gtd::due::DEFAULT_DUE_DAYS)
                .clamp(gtd::due::MIN_DUE_DAYS, gtd::due::MAX_DUE_DAYS);
            let days_before = DUE_DAYS.swap(days, Ordering::Relaxed);
            learn_offset(host);
            host.watch_file(&gtd_dir());
            // Counted once shown, not as Winter starts; again when what is
            // counted changed under a segment already counting.
            let changed = before != named || days_before != days;
            if changed && COUNTED.load(Ordering::Relaxed) {
                show_due(host);
            }
        }
        Event::Shown => {
            learn_offset(host);
            show_due(host);
        }
        Event::FileChanged(path) if *path == gtd_dir() => show_due(host),
        Event::Timer(name) if name == DUE_SEGMENT => show_due(host),
        Event::Clicked(name) if name == DUE_SEGMENT => {
            learn_offset(host);
            host.open_view(TODAY_VIEW);
        }
        _ => {}
    }
}

/// Have the segment count the GTD tasks due soon, hidden while none is,
/// and count again as the day ends.
fn show_due(host: &mut dyn Host) {
    let store = GtdStore::new(gtd_dir());
    let tasks = store.load_all_tasks();
    let today = today();
    let days = DUE_DAYS.load(Ordering::Relaxed);
    let soon = gtd::due::due_soon(&tasks, &store, today, days);
    host.set_status(DUE_SEGMENT, gtd::due::due_status(&soon, today, days));
    COUNTED.store(true, Ordering::Relaxed);
    host.set_timer(DUE_SEGMENT, until_tomorrow());
}

/// How long until the day ends by the local clock.
fn until_tomorrow() -> Duration {
    let local = now() + i64::from(UTC_OFFSET.load(Ordering::Relaxed));
    let left = DAY_SECONDS - local.rem_euclid(DAY_SECONDS);
    Duration::from_secs(u64::try_from(left).unwrap_or(1))
}

/// The folder Agenda keeps its files in: the one the settings name, or its
/// own directory while none is (the temporary one, for a host that gives
/// it none), never wherever Winter happened to start.
fn folder() -> PathBuf {
    let named = FOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    match named.is_empty() {
        true => std::env::var_os(DATA_DIR_VARIABLE).map_or_else(std::env::temp_dir, PathBuf::from),
        false => expand_home(&named),
    }
}

/// The folder the events are kept in.
fn calendar_dir() -> PathBuf {
    folder().join(CALENDAR_DIR)
}

/// The folder the tasks are kept in.
fn gtd_dir() -> PathBuf {
    folder().join(GTD_DIR)
}

/// The events, and the tasks due, in the folder the settings name.
fn calendar_store() -> CalendarStore {
    CalendarStore::new(calendar_dir(), Some(GtdStore::new(gtd_dir())))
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
        let package = include_str!("../package.darl");
        for command in registry.commands() {
            assert!(command.title.starts_with("Agenda: "), "{}", command.id);
            let listed = format!("\"{}\" = {{ title = \"{}\" }}", command.id, command.title);
            assert!(
                package.contains(&listed),
                "package.darl lists {}",
                command.id
            );
        }
        assert_eq!(registry.views().len(), 3);
    }
}

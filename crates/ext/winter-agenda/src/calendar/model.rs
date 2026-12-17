//! Models for Calendar events and agenda views.

use std::path::PathBuf;

// ========================================================================
// Data Structures
// ========================================================================

/// A calendar event parsed from a calendar Markdown file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarEvent {
    pub date: String, // "YYYY-MM-DD"
    pub end_time: Option<String>,
    pub file_path: PathBuf,
    pub line_number: usize,
    /// The indented lines written under it, trimmed.
    pub notes: Vec<String>,
    pub start_time: Option<String>,
    pub title: String,
}

/// An entry on the day agenda: either a calendar event or a due GTD task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgendaItem {
    Event(CalendarEvent),
    GtdTask {
        checked: bool,
        priority: Option<String>,
        title: String,
    },
}

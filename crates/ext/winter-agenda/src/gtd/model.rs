//! Data models for Getting Things Done (GTD).

use std::path::PathBuf;

// ========================================================================
// Data Structures
// ========================================================================

/// The standard GTD list categories.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GtdList {
    Inbox,
    NextActions,
    Projects,
    WaitingFor,
    SomedayMaybe,
    Archive,
}

/// The status keyword of a task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GtdKeyword {
    Todo,
    Next,
    Waiting,
    Someday,
    Done,
    Cancelled,
}

/// Task priority cookie: [#A], [#B], [#C].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GtdPriority {
    A,
    B,
    C,
}

/// A checklist item nested under a GTD task.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GtdSubtask {
    pub checked: bool,
    pub title: String,
}

/// A parsed GTD task item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GtdTask {
    pub checked: bool,
    pub contexts: Vec<String>,
    pub created: Option<String>,
    pub details: Vec<String>,
    pub due: Option<String>,
    pub file_path: PathBuf,
    pub keyword: GtdKeyword,
    pub line_number: usize,
    pub priority: Option<GtdPriority>,
    pub project: Option<String>,
    pub subtasks: Vec<GtdSubtask>,
    pub title: String,
}

// ========================================================================
// GtdKeyword
// ========================================================================

impl GtdKeyword {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Todo => "TODO",
            Self::Next => "NEXT",
            Self::Waiting => "WAITING",
            Self::Someday => "SOMEDAY",
            Self::Done => "DONE",
            Self::Cancelled => "CANCELLED",
        }
    }

    pub fn from_keyword(s: &str) -> Option<Self> {
        match s {
            "TODO" => Some(Self::Todo),
            "NEXT" => Some(Self::Next),
            "WAITING" => Some(Self::Waiting),
            "SOMEDAY" => Some(Self::Someday),
            "DONE" => Some(Self::Done),
            "CANCELLED" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

impl std::str::FromStr for GtdKeyword {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_keyword(s).ok_or(())
    }
}

// ========================================================================
// GtdPriority
// ========================================================================

impl GtdPriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }

    pub fn from_char(c: char) -> Option<Self> {
        match c {
            'A' | 'a' => Some(Self::A),
            'B' | 'b' => Some(Self::B),
            'C' | 'c' => Some(Self::C),
            _ => None,
        }
    }
}

// ========================================================================
// GtdList
// ========================================================================

impl GtdList {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::NextActions => "Next Actions",
            Self::Projects => "Projects",
            Self::WaitingFor => "Waiting For",
            Self::SomedayMaybe => "Someday / Maybe",
            Self::Archive => "Archive",
        }
    }
}

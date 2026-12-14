//! Locate: the whole disk searched for a name as the typing pauses, with
//! `plocate` or `locate` (or `mdfind` on macOS, `es` on Windows).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use misty::picker::{
    Action, ActionId, Feed, Highlights, MatchOn, Matching, Resume, Row, RowKey, Source,
};
use winter_model::paint::IconKind;
use winter_model::path::abbreviate_home;

use super::stream::{place_key, stream_lines};
use super::subject::Subject;
use crate::window::picker::Preview;
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::IconRow;

// ========================================================================
// Constants
// ========================================================================

/// The shortest name searched for.
const MIN_LOCATE_CHARS: usize = 2;

/// What a buffer of the paths found is called.
const LOCATE_NAME: &str = "Locate";

/// Said when no locate program is installed.
const NO_LOCATE: &str = "locate command not found (install plocate or locate)";

// ========================================================================
// Data Structures
// ========================================================================

/// The disk, searched by name.
pub(in crate::window) struct LocateSource {
    /// What each row found: a file or a folder.
    found: Arc<Mutex<HashMap<RowKey, Subject>>>,
}

// ========================================================================
// LocateSource
// ========================================================================

impl LocateSource {
    /// What `row` found.
    fn subject(&self, row: RowKey) -> Option<Subject> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found.get(&row).cloned()
    }

    pub(in crate::window) fn new() -> Self {
        Self {
            found: Arc::default(),
        }
    }
}

impl Source<WindowOutcome, Preview> for LocateSource {
    fn id(&self) -> &'static str {
        "locate"
    }

    /// Every row leads with its file's or folder's icon.
    fn shows_icons(&self) -> bool {
        true
    }

    fn title(&self) -> String {
        "Locate Everywhere".to_string()
    }

    fn name(&self) -> String {
        LOCATE_NAME.to_string()
    }

    fn placeholder(&self) -> String {
        "File name, anywhere on disk".to_string()
    }

    fn matching(&self) -> Matching {
        Matching::BySource(MatchOn::LABEL)
    }

    fn resume(&self) -> Resume {
        Resume::Continue
    }

    fn feed(&mut self, query: &str) -> Feed {
        let pattern = query.trim();
        if pattern.chars().count() < MIN_LOCATE_CHARS {
            return Feed::Fixed(Vec::new());
        }
        let Some(program) = locate_program() else {
            return Feed::Failed(NO_LOCATE.to_string());
        };
        let mut command = Command::new(program);
        match program {
            "mdfind" => command.args(["-name", pattern]),
            "es" => command.args([pattern]),
            _ => command.args(["-i", pattern]),
        };
        let found = Arc::clone(&self.found);
        stream_lines(command, NO_LOCATE, move |line| {
            let path = PathBuf::from(String::from_utf8_lossy(line).trim_end().to_string());
            if path.as_os_str().is_empty() {
                return None;
            }
            let key = place_key(&path.to_string_lossy(), 0, 0);
            let dir = path.is_dir();
            let row = path_row(key, &path, dir);
            let subject = match dir {
                true => Subject::Dir(path),
                false => Subject::File(path),
            };
            found
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, subject);
            Some(row)
        })
    }

    fn highlights(&self, row: &Row, query: &str) -> Highlights {
        let part = query.trim().to_lowercase();
        let lower = row.label.to_lowercase();
        let label = match lower.rfind(&part) {
            Some(at) if !part.is_empty() => {
                let start = lower[..at].chars().count();
                (start..start + part.chars().count()).collect()
            }
            Some(_) | None => Vec::new(),
        };
        Highlights {
            label,
            ..Highlights::default()
        }
    }

    fn actions(&self, row: RowKey) -> Vec<Action> {
        self.subject(row)
            .map(|subject| subject.actions())
            .unwrap_or_default()
    }

    fn run(&mut self, action: ActionId, row: RowKey, _query: &str) -> Option<WindowOutcome> {
        self.subject(row)?.run(action)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A path's row: the path, home shortened, with a folder's or a file's icon.
fn path_row(key: RowKey, path: &Path, dir: bool) -> Row {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let icon = match dir {
        true => IconKind::Dir {
            expanded: false,
            name,
        },
        false => IconKind::File { name },
    };
    Row::new(key, abbreviate_home(path)).with_icon_kind(icon)
}

/// The locate program this machine has, looked for once.
fn locate_program() -> Option<&'static str> {
    static PROGRAM: OnceLock<Option<&'static str>> = OnceLock::new();
    *PROGRAM.get_or_init(|| {
        if cfg!(target_os = "macos") {
            return Some("mdfind");
        }
        if cfg!(target_os = "windows") {
            return Some("es");
        }
        ["plocate", "locate"].into_iter().find(|candidate| {
            Command::new(candidate)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        })
    })
}

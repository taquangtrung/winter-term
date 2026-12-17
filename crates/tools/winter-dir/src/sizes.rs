//! Directory sizes: each directory on screen walked for its total, one at a
//! time, the walks stopped when sizes are turned off. Totals are kept when the
//! root changes, so a directory stepped back into shows its sizes at once, and
//! are shared by every Dir tab in the program, so a tab opened after another
//! closed shows the totals it walked. A total is walked again only when
//! something says it changed (the watch, or a reload), and shows its old
//! value meanwhile. The program's totals are kept in a file across restarts
//! (see [`keep_sizes_in`]), read back when sizes are first shown, and walked
//! again, since anything may have changed while Winter was not running.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock, PoisonError};
use std::time::Instant;

use winter_model::editor::{DirTotal, EditorOutcome, JobRequest};

use super::DirEditor;
use super::tree::Row;

// ========================================================================
// Constants
// ========================================================================

/// How many totals are kept before a root change drops those away from it.
pub(super) const MAX_KEPT_SIZES: usize = 10_000;

/// Between a total's bytes and its directory, on a line of the kept file.
const KEPT_SEPARATOR: char = '\t';

// ========================================================================
// Statics
// ========================================================================

/// The file the program's totals are kept in across restarts, which only the
/// program sets: a test never reads or writes the user's.
static KEPT_FILE: OnceLock<PathBuf> = OnceLock::new();

/// Read the kept totals once, when sizes are first shown.
static KEPT_READ: Once = Once::new();

// ========================================================================
// Data Structures
// ========================================================================

/// A directory's walked total.
#[derive(Clone, Copy, Debug)]
pub(super) struct SizeEntry {
    /// Bytes under the directory.
    pub(super) bytes: u64,
    /// When something said it changed since it was walked, so it is to be
    /// walked again.
    pub(super) changed_at: Option<Instant>,
}

/// Walked totals, by directory, shared by every Dir tab holding the same
/// handle: by default ([`SharedSizes::program`]) every tab in the program.
#[derive(Clone, Debug, Default)]
pub(super) struct SharedSizes(Arc<Mutex<HashMap<PathBuf, SizeEntry>>>);

// ========================================================================
// SharedSizes
// ========================================================================

impl SharedSizes {
    /// The totals every Dir tab in the program shares, so one walked in a
    /// tab since closed shows at once. A test of this crate gets totals of
    /// its own instead, so tests running side by side see only theirs.
    pub(super) fn program() -> Self {
        static PROGRAM: OnceLock<SharedSizes> = OnceLock::new();
        match cfg!(test) {
            true => Self::default(),
            false => PROGRAM.get_or_init(Self::default).clone(),
        }
    }

    /// The totals, for a look or a change. A tab that panicked holding them
    /// left whole entries behind, which are still good to read.
    pub(super) fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, SizeEntry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Add the totals kept from the last run, the first time sizes are shown,
    /// each marked changed: it shows at once and is walked again. A total
    /// already walked in this run is newer, and stays.
    pub(super) fn read_kept(&self) {
        KEPT_READ.call_once(|| {
            let Some(text) = KEPT_FILE
                .get()
                .and_then(|path| std::fs::read_to_string(path).ok())
            else {
                return;
            };
            let now = Instant::now();
            let mut sizes = self.lock();
            for (path, bytes) in text.lines().filter_map(parse_kept_line) {
                sizes.entry(path).or_insert(SizeEntry {
                    bytes,
                    changed_at: Some(now),
                });
            }
        });
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Keep the program's totals in `path` across restarts. Called once, by the
/// program alone.
pub fn keep_sizes_in(path: PathBuf) {
    let _ = KEPT_FILE.set(path);
}

/// Write the program's totals to the kept file, for the next run. Nothing is
/// written when sizes were never shown this run: the file still holds the
/// last run's totals, which an empty write would lose.
pub fn save_kept_sizes() -> io::Result<()> {
    let Some(path) = KEPT_FILE.get() else {
        return Ok(());
    };
    if !KEPT_READ.is_completed() {
        return Ok(());
    }
    let sizes = SharedSizes::program();
    let text: String = sizes
        .lock()
        .iter()
        .filter_map(|(dir, entry)| kept_line(dir, entry.bytes))
        .collect();
    winter_base::persist::write_atomic(path, text)
}

/// A total as the kept file holds it: one line, bytes then directory. A
/// directory whose name is not text, or holds a line break, is not kept.
pub(super) fn kept_line(dir: &Path, bytes: u64) -> Option<String> {
    let dir = dir.to_str().filter(|dir| !dir.contains('\n'))?;
    Some(format!("{bytes}{KEPT_SEPARATOR}{dir}\n"))
}

/// The directory and total a line of the kept file holds.
pub(super) fn parse_kept_line(line: &str) -> Option<(PathBuf, u64)> {
    let (bytes, dir) = line.split_once(KEPT_SEPARATOR)?;
    Some((PathBuf::from(dir), bytes.parse().ok()?))
}

// ========================================================================
// DirEditor: sizes
// ========================================================================

impl DirEditor {
    /// The walked total for a directory row: `None` for a file, or while its
    /// first walk is still running. A total being walked again shows the old
    /// one until the new one lands.
    pub(super) fn dir_size(&self, row: &Row) -> Option<u64> {
        if !self.show_sizes || !row.entry.is_dir() {
            return None;
        }
        self.sizes
            .lock()
            .get(&row.entry.path)
            .map(|entry| entry.bytes)
    }

    /// Whether `row` is the directory whose walk is under way, which wears
    /// the spinner.
    pub(super) fn is_walking(&self, row: &Row) -> bool {
        self.sizing.as_ref() == Some(&row.entry.path)
    }

    /// Turn directory sizes on or off. Turning them off asks for no more
    /// walks; the one under way finishes, and its answer asks for nothing.
    /// Cancelling it would cancel every job of the tab with it: a move or an
    /// archive half done, with nothing said.
    pub(super) fn toggle_sizes(&mut self) -> EditorOutcome {
        self.show_sizes = !self.show_sizes;
        if !self.show_sizes {
            self.sizing = None;
            return EditorOutcome::Consumed;
        }
        self.sizes.read_kept();
        self.request_next_size()
    }

    /// Ask for the first directory on screen whose size is not known yet, or
    /// failing that the first whose total changed. One at a time, so a
    /// listing of a thousand directories does not start a thousand walks:
    /// each answer asks for the next, and nothing is asked while a walk is
    /// still under way.
    pub(super) fn request_next_size(&mut self) -> EditorOutcome {
        if !self.show_sizes || self.sizing.is_some() {
            return EditorOutcome::Consumed;
        }
        match self.next_unsized() {
            Some(path) => {
                self.sizing = Some(path.clone());
                self.walk_started = Some(Instant::now());
                EditorOutcome::Job(JobRequest::DirSize(path))
            }
            None => EditorOutcome::Consumed,
        }
    }

    /// The directory on screen to walk next: one never walked before one
    /// whose total changed, so what shows nothing fills in first.
    pub(super) fn next_unsized(&self) -> Option<PathBuf> {
        let dirs = || {
            self.entries()
                .filter(|row| row.entry.is_dir())
                .map(|row| &row.entry.path)
        };
        dirs()
            .find(|path| !self.sizes.lock().contains_key(*path))
            .or_else(|| {
                dirs().find(|path| {
                    self.sizes
                        .lock()
                        .get(*path)
                        .is_some_and(|entry| entry.changed_at.is_some())
                })
            })
            .cloned()
    }

    /// Keep the total a walk of `path` found, and those of the directories
    /// under it it summed on its way. A total marked changed after the walk
    /// started stays marked: the walk may have counted what a delete removed
    /// as it ran.
    pub(super) fn record_sizes(&mut self, path: PathBuf, bytes: u64, inner: Vec<DirTotal>) {
        let started = self.walk_started;
        let mut sizes = self.sizes.lock();
        let totals = std::iter::once(DirTotal { bytes, path }).chain(inner);
        for total in totals {
            let changed_at = sizes
                .get(&total.path)
                .and_then(|entry| entry.changed_at)
                .filter(|at| started.is_some_and(|started| *at >= started));
            let entry = SizeEntry {
                bytes: total.bytes,
                changed_at,
            };
            sizes.insert(total.path, entry);
        }
    }

    /// Mark the totals over each of `paths` as changed, those of the
    /// directories holding it at any depth, and ask for walks: the rows keep
    /// their old totals until the new ones land.
    pub(super) fn mark_sizes_changed(&mut self, paths: &[PathBuf]) {
        let now = Instant::now();
        let mut sizes = self.sizes.lock();
        for dir in paths.iter().flat_map(|path| path.ancestors()) {
            if let Some(entry) = sizes.get_mut(dir) {
                entry.changed_at = Some(now);
            }
        }
        drop(sizes);
        self.sizes_due = self.show_sizes;
    }

    /// Mark the totals of the directories on screen as changed and ask for
    /// walks, for a reload: what changed in a folder shown closed reaches no
    /// watch, so asking again is how its total catches up.
    pub(super) fn mark_listed_sizes_changed(&mut self) {
        let now = Instant::now();
        let mut sizes = self.sizes.lock();
        for row in self.entries() {
            if let Some(entry) = sizes.get_mut(&row.entry.path) {
                entry.changed_at = Some(now);
            }
        }
        drop(sizes);
        self.sizes_due = self.show_sizes;
    }

    /// Once past [`MAX_KEPT_SIZES`], drop the totals away from `root`: keep
    /// those under it, and the rows of each directory above it, the way back
    /// up.
    pub(super) fn trim_sizes_around(&mut self, root: &Path) {
        let mut sizes = self.sizes.lock();
        if sizes.len() <= MAX_KEPT_SIZES {
            return;
        }
        sizes.retain(|path, _| {
            path.starts_with(root) || path.parent().is_some_and(|parent| root.starts_with(parent))
        });
    }
}

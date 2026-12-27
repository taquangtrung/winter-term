//! A running window's layout, kept on disk as it changes, so a crash costs
//! no tabs: the copy goes when the window quits, and one left by a window
//! that ended any other way is what the next start restores.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use winter_base::persist::write_atomic;
use winter_base::window_lock::{LOCK_EXTENSION, hold, is_running, window_name};

use super::Session;

// ========================================================================
// Constants
// ========================================================================

/// The folder of the copies, in the state directory.
const FOLDER_NAME: &str = "windows";

/// What a copy's file name ends with.
const COPY_EXTENSION: &str = "json";

/// How long a change waits to be written, so a burst of them (a layout
/// restored, tabs closed one after another) is written once.
const WRITE_DELAY: Duration = Duration::from_secs(1);

// ========================================================================
// Data Structures
// ========================================================================

/// The copy of this window's layout, and when it is next to be written.
pub struct LiveLayout {
    /// How the window was arranged when last looked at.
    arrangement: String,
    /// When a change is to be written.
    due: Option<Instant>,
    folder: PathBuf,
    /// Held from the first copy until the process ends.
    lock: Option<File>,
    /// What this window's files are named for.
    window: String,
}

// ========================================================================
// LiveLayout Implementations
// ========================================================================

impl LiveLayout {
    /// The copy kept in the state directory; `None` without one.
    pub fn open() -> Option<Self> {
        Some(Self::new(crate::paths::state_file(FOLDER_NAME)?))
    }

    /// A copy kept in `folder`, which is made with it.
    pub fn new(folder: PathBuf) -> Self {
        Self {
            arrangement: String::new(),
            due: None,
            folder,
            lock: None,
            window: window_name(),
        }
    }

    /// The layout of the window that ended last without quitting, now this
    /// window's own copy: no other start takes it, and it is still there
    /// should this one end before it writes.
    pub fn take_left(&mut self) -> Option<Session> {
        let mut left: Vec<(SystemTime, PathBuf)> = self
            .ended()
            .into_iter()
            .filter_map(|at| Some((fs::metadata(&at).ok()?.modified().ok()?, at)))
            .collect();
        left.sort();
        left.into_iter().rev().find_map(|(_, at)| {
            self.hold_lock().ok()?;
            let own = self.copy();
            fs::rename(&at, &own).ok()?;
            let _ = fs::remove_file(at.with_extension(LOCK_EXTENSION));
            Session::load_from(&own)
        })
    }

    /// Notes at `now` that the window is arranged as `arrangement` says, due
    /// to be written where that is new.
    pub fn note(&mut self, arrangement: String, now: Instant) {
        if arrangement != self.arrangement {
            self.arrangement = arrangement;
            self.due.get_or_insert(now + WRITE_DELAY);
        }
    }

    /// When the copy is next to be written; `None` while it is up to date.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Whether the copy is due by `now`, spending the change.
    pub fn take_due(&mut self, now: Instant) -> bool {
        self.due.take_if(|due| *due <= now).is_some()
    }

    /// Writes `session` as the copy.
    pub fn write(&mut self, session: &Session) -> io::Result<()> {
        self.hold_lock()?;
        let json = serde_json::to_string(session).map_err(io::Error::other)?;
        write_atomic(&self.copy(), json)
    }

    /// Removes the copy, which nothing is to restore: the window is quitting,
    /// or was told to restore nothing.
    pub fn forget(&mut self) {
        self.arrangement.clear();
        self.due = None;
        if self.lock.take().is_some() {
            remove(&self.copy());
        }
    }

    /// Removes the copies windows that ended left: this one, quitting now,
    /// is the last the user had.
    pub fn forget_left(&self) {
        for at in self.ended() {
            remove(&at);
        }
    }

    /// Removes the copy this process kept before a reload replaced its
    /// image, the reload having handed the window over whole.
    pub fn forget_reloaded(&self) {
        let own = format!("{}-", std::process::id());
        for at in self.ended() {
            if window_of(&at).is_some_and(|window| window.starts_with(&own)) {
                remove(&at);
            }
        }
    }

    /// Where this window's copy is.
    fn copy(&self) -> PathBuf {
        self.folder
            .join(&self.window)
            .with_extension(COPY_EXTENSION)
    }

    /// Takes this window's lock, which says its copy is in use.
    fn hold_lock(&mut self) -> io::Result<()> {
        if self.lock.is_none() {
            self.lock = Some(hold(&self.copy().with_extension(LOCK_EXTENSION))?);
        }
        Ok(())
    }

    /// The copies of windows that no longer run.
    fn ended(&self) -> Vec<PathBuf> {
        let entries = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        entries
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().is_some_and(|end| end == COPY_EXTENSION)
                    && window_of(path).is_some_and(|window| {
                        window != self.window && !is_running(&self.folder, window)
                    })
            })
            .collect()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The window the copy at `path` is of.
fn window_of(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

/// Removes the copy at `path` and the lock beside it.
fn remove(path: &Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(path.with_extension(LOCK_EXTENSION));
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test `name`'s own.
    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("winter-live-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// A session told apart by its workspace, `name`.
    fn session(name: &str) -> Session {
        serde_json::from_str(&format!(
            r#"{{"version":1,"focused":0,"layout":{{"t":"Group","active":0,"ids":[0]}},"panes":[],"workspace":"{name}"}}"#
        ))
        .expect("reads")
    }

    /// Lets go of `window` as its process ending does, once no program
    /// another test was just starting still holds its lock.
    fn end(window: LiveLayout) {
        let (folder, name) = (window.folder.clone(), window.window.clone());
        drop(window);
        let deadline = Instant::now() + Duration::from_secs(10);
        while is_running(&folder, &name) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The workspace of what `window` finds left.
    fn left(window: &mut LiveLayout) -> Option<String> {
        window.take_left()?.workspace
    }

    #[test]
    fn test_only_a_window_that_ended_leaves_its_layout_and_to_one_start() {
        let folder = folder("ended");
        let mut crashed = LiveLayout::new(folder.clone());
        crashed.write(&session("work")).expect("written");
        assert_eq!(left(&mut LiveLayout::new(folder.clone())), None, "in use");
        // Dropped, not forgotten: the lock goes as it does with a process.
        end(crashed);
        let mut next = LiveLayout::new(folder.clone());
        assert_eq!(left(&mut next).as_deref(), Some("work"));
        assert_eq!(left(&mut LiveLayout::new(folder.clone())), None, "taken");
        // One that ends before it wrote anything leaves what it took.
        end(next);
        let mut third = LiveLayout::new(folder.clone());
        assert_eq!(left(&mut third).as_deref(), Some("work"));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn test_quitting_leaves_nothing_but_a_running_windows_layout() {
        let folder = folder("quit");
        let mut running = LiveLayout::new(folder.clone());
        running.write(&session("running")).expect("written");
        let mut crashed = LiveLayout::new(folder.clone());
        crashed.write(&session("crashed")).expect("written");
        end(crashed);
        let mut quitting = LiveLayout::new(folder.clone());
        quitting.write(&session("quitting")).expect("written");
        quitting.forget();
        quitting.forget_left();
        end(running);
        let mut next = LiveLayout::new(folder.clone());
        assert_eq!(left(&mut next).as_deref(), Some("running"));
        assert_eq!(left(&mut LiveLayout::new(folder.clone())), None);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn test_an_unreadable_copy_is_passed_over_for_the_one_before() {
        let folder = folder("unreadable");
        let mut older = LiveLayout::new(folder.clone());
        older.write(&session("older")).expect("written");
        end(older);
        std::thread::sleep(Duration::from_millis(20));
        fs::write(folder.join("1-1.json"), "{").expect("written");
        let mut next = LiveLayout::new(folder.clone());
        assert_eq!(left(&mut next).as_deref(), Some("older"));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn test_changes_are_written_once_and_an_unchanged_window_not_again() {
        let mut live = LiveLayout::new(folder("due"));
        let start = Instant::now();
        live.note("one tab".into(), start);
        live.note("two tabs".into(), start + WRITE_DELAY / 2);
        assert_eq!(live.due(), Some(start + WRITE_DELAY), "not pushed back");
        assert!(!live.take_due(start));
        assert!(live.take_due(start + WRITE_DELAY));
        live.note("two tabs".into(), start + WRITE_DELAY);
        assert_eq!(live.due(), None);
    }
}

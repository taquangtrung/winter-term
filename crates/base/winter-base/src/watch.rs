//! What the file watchers share: telling a change from a look, and waiting
//! a burst of changes out so it is read twice at most, once just after it
//! starts and once after it has gone quiet; and [`FileWatch`], the watch on
//! one file, or on every file under a folder, that an editor or a view keeps
//! while it is shown; and [`PresenceWatch`], one watch over whether many
//! files are there at all, which a tab strip shows whether or not they are.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::wake::wake_window;

// ========================================================================
// Constants
// ========================================================================

/// How a watched file waits a burst out: read soon after it starts, so the
/// write it is part of has finished, and again once the file is quiet.
const FILE_PACE: Pace = Pace {
    lead: Duration::from_millis(100),
    max_wait: Duration::from_secs(2),
    quiet: Duration::from_millis(300),
};

// ========================================================================
// Data Structures
// ========================================================================

/// Changes waited out at a pace of their own: each run of them is read just
/// after it starts, once it has been quiet long enough, and every so often
/// while it never goes quiet.
#[derive(Clone, Copy, Debug)]
pub struct Debounce {
    burst: Option<Burst>,
    pace: Pace,
}

/// How long a watcher waits a burst out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pace {
    /// How long after a burst's first change it is read: long enough for the
    /// write the change is part of to finish.
    pub lead: Duration,
    /// The longest a burst that never goes quiet waits between two reads.
    pub max_wait: Duration,
    /// How long the tree must be quiet after a burst's last change before
    /// it is read again.
    pub quiet: Duration,
}

/// The platform's notifications on one file, waited out as [`Debounce`]
/// waits them. The file's folder is what is watched, so a save that writes a
/// new file over the old one (a rename, as most editors and builds save) is
/// seen as well as one written in place. The watcher's thread wakes the
/// window when there is news, so a quiet file costs nothing.
pub struct FileWatch {
    /// What is watched for while its folder is missing and the nearest
    /// folder above it is watched in its place, to move onto once made.
    awaited: Option<Target>,
    changes: Debounce,
    events: mpsc::Receiver<()>,
    news: Arc<AtomicBool>,
    /// Kept for as long as the file is watched: dropped, the notifications
    /// stop.
    _watcher: RecommendedWatcher,
}

/// One watch over whether files are there: the folders of every file it is
/// given, telling which of them were made, removed, or renamed, never what
/// was written into one, so a busy file costs nothing. A folder removed
/// counts for every file in it. The watcher's thread wakes the window when
/// there is news; it starts with the first file given.
#[derive(Default)]
pub struct PresenceWatch {
    /// The folders watched, each with how many of the files are in it.
    folders: HashMap<PathBuf, usize>,
    /// The files whose presence may have changed since the last take.
    news: Arc<Mutex<Vec<PathBuf>>>,
    /// The files asked after, shared with the watcher's thread.
    wanted: Arc<Mutex<HashSet<PathBuf>>>,
    /// The watcher, once a file is given.
    watcher: Option<RecommendedWatcher>,
}

/// What a [`FileWatch`] watches.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    /// One file, by its path.
    File(PathBuf),
    /// Every file under a folder.
    Tree(PathBuf),
}

/// One run of changes, from its first until it has gone quiet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Burst {
    first: Instant,
    last: Instant,
    /// Whether changes have arrived since the last read.
    pending: bool,
    /// When the burst was last read, if it has been.
    read_at: Option<Instant>,
}

// ========================================================================
// Debounce
// ========================================================================

impl Debounce {
    /// Nothing waited on yet, at `pace`.
    pub fn new(pace: Pace) -> Self {
        Self { burst: None, pace }
    }

    /// Take in a change that arrived at `now`: it opens a burst, or extends
    /// the one under way. A burst read and quiet since is over, so the
    /// change starts the next.
    pub fn take_change(&mut self, now: Instant) {
        match self.burst.as_mut() {
            Some(open) if open.pending || now.duration_since(open.last) < self.pace.quiet => {
                open.last = now;
                open.pending = true;
            }
            _ => {
                self.burst = Some(Burst {
                    first: now,
                    last: now,
                    pending: true,
                    read_at: None,
                });
            }
        }
    }

    /// When the changes waiting to be read fall due: just after the burst
    /// starts if it has not been read yet, once it has been quiet long
    /// enough, or once it has waited as long as it may, whichever comes
    /// first. `None` with nothing waiting.
    pub fn due_at(&self) -> Option<Instant> {
        let burst = self.burst.filter(|burst| burst.pending)?;
        let quiet = burst.last + self.pace.quiet;
        let overdue = burst.read_at.unwrap_or(burst.first) + self.pace.max_wait;
        let lead = match burst.read_at {
            None => burst.first + self.pace.lead,
            Some(_) => quiet,
        };
        Some(lead.min(quiet).min(overdue))
    }

    /// Whether the burst has waited as long as one may between two reads.
    pub fn is_overdue(&self, now: Instant) -> bool {
        self.burst.is_some_and(|burst| {
            now.duration_since(burst.read_at.unwrap_or(burst.first)) >= self.pace.max_wait
        })
    }

    /// Whether changes are waiting that are due to be read at `now`.
    pub fn is_due(&self, now: Instant) -> bool {
        self.due_at().is_some_and(|due| now >= due)
    }

    /// Note the changes waiting as read at `now`.
    pub fn mark_read(&mut self, now: Instant) {
        if let Some(open) = self.burst.as_mut() {
            open.pending = false;
            open.read_at = Some(now);
        }
    }

    /// Whether the changes waiting are due at `now`, noting them read when
    /// they are.
    pub fn take_due(&mut self, now: Instant) -> bool {
        let due = self.is_due(now);
        if due {
            self.mark_read(now);
        }
        due
    }

    /// Keep the changes last read waiting, for a reader that was not ready
    /// to take them yet.
    pub fn defer(&mut self) {
        if let Some(open) = self.burst.as_mut() {
            open.pending = true;
        }
    }
}

// ========================================================================
// FileWatch
// ========================================================================

impl FileWatch {
    /// Watch the file at `path`, in a folder not made yet too: its making
    /// is a change. `None` for a file on another machine, one with no
    /// folder, or where the platform cannot watch: what holds it then reads
    /// it again only when asked.
    pub fn start(path: &Path) -> Option<Self> {
        if crate::remote::parse(path).is_some() {
            return None;
        }
        path.parent()
            .filter(|folder| !folder.as_os_str().is_empty())?;
        Self::arm(Target::File(path.to_path_buf()))
    }

    /// Watch every file under the folder `folder`, at any depth, those made
    /// after it started too: a change to any of them is a change, and so is
    /// the folder's making when it is not there yet. `None` as for
    /// [`Self::start`].
    pub fn tree(folder: &Path) -> Option<Self> {
        if crate::remote::parse(folder).is_some() {
            return None;
        }
        Self::arm(Target::Tree(folder.to_path_buf()))
    }

    /// Watch `target`'s folder, or while it is missing the nearest folder
    /// above it, for the next folder down toward it being made.
    fn arm(target: Target) -> Option<Self> {
        let folder = match &target {
            Target::File(path) => path.parent()?.to_path_buf(),
            Target::Tree(folder) => folder.clone(),
        };
        let folder = folder.as_path();
        if folder.is_dir() {
            return match &target {
                Target::File(path) => {
                    let name: OsString = path.file_name()?.to_os_string();
                    let about =
                        move |changed: &Path| changed.file_name() == Some(name.as_os_str());
                    Self::watching(folder, RecursiveMode::NonRecursive, about, None)
                }
                Target::Tree(_) => {
                    Self::watching(folder, RecursiveMode::Recursive, |_: &Path| true, None)
                }
            };
        }
        let base = folder.ancestors().skip(1).find(|above| above.is_dir())?;
        let step = base.join(folder.strip_prefix(base).ok()?.components().next()?);
        let made = step.clone();
        let about = move |changed: &Path| changed == made;
        let watch = Self::watching(base, RecursiveMode::NonRecursive, about, Some(target))?;
        // Made between the look and the watch starting: no event will say so.
        if step.is_dir() {
            watch.news.store(true, Ordering::Release);
        }
        Some(watch)
    }

    /// Watch `folder` as `mode` says, a change to a path `about` takes in
    /// being one, standing in for `awaited` when it is missing.
    fn watching(
        folder: &Path,
        mode: RecursiveMode,
        about: impl Fn(&Path) -> bool + Send + 'static,
        awaited: Option<Target>,
    ) -> Option<Self> {
        let (tx, events) = mpsc::channel();
        let news = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&news);
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let Ok(event) = result else {
                    return;
                };
                let about_it = event.paths.iter().any(|changed| about(changed));
                if about_it && is_content_change(&event.kind) && tx.send(()).is_ok() {
                    flag.store(true, Ordering::Release);
                    wake_window();
                }
            })
            .ok()?;
        watcher.watch(folder, mode).ok()?;
        Some(Self {
            awaited,
            changes: Debounce::new(FILE_PACE),
            events,
            news,
            _watcher: watcher,
        })
    }

    /// When the holder should next call [`Self::changed`]: at once when the
    /// watcher has news, when a burst's next read falls due, and never while
    /// nothing has changed, since the watcher wakes the window itself.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        if self.news.load(Ordering::Acquire) {
            return Some(now);
        }
        self.changes.due_at()
    }

    /// Whether the file is to be read again at `now`: the changes that
    /// arrived since the last call are taken in, and a read falls due as the
    /// burst they belong to says. A missing folder made since is a change at
    /// once, the watch moved onto it.
    pub fn changed(&mut self, now: Instant) -> bool {
        // Cleared before the channel is read, so a change sent while it is
        // being read leaves the flag set for the next look.
        let news = self.news.swap(false, Ordering::AcqRel);
        let mut arrived = false;
        while let Ok(()) = self.events.try_recv() {
            arrived = true;
            self.changes.take_change(now);
        }
        match self.awaited.clone() {
            Some(target) if news || arrived => self.rearm(target),
            Some(_) => false,
            None => self.changes.take_due(now),
        }
    }

    /// Move the watch toward `target` after a folder on the way to it was
    /// made; whether it reached it, its file then possibly there.
    fn rearm(&mut self, target: Target) -> bool {
        match Self::arm(target) {
            Some(watch) => {
                *self = watch;
                self.awaited.is_none()
            }
            None => false,
        }
    }
}

// ========================================================================
// PresenceWatch
// ========================================================================

impl PresenceWatch {
    /// Watch whether the file at `path` is there. A file on another
    /// machine, one with no folder, or one where the platform cannot watch
    /// is left out: it is looked at only when its holder looks.
    pub fn watch(&mut self, path: &Path) {
        if crate::remote::parse(path).is_some() {
            return;
        }
        let Some(folder) = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        else {
            return;
        };
        if !lock(&self.wanted).insert(path.to_path_buf()) {
            return;
        }
        let count = self.folders.entry(folder.to_path_buf()).or_default();
        *count += 1;
        if *count > 1 {
            return;
        }
        if self.watcher.is_none() {
            self.watcher = self.start();
        }
        if let Some(watcher) = self.watcher.as_mut() {
            let _ = watcher.watch(folder, RecursiveMode::NonRecursive);
        }
    }

    /// Stop watching whether the file at `path` is there, and its folder
    /// once no other file given is in it.
    pub fn unwatch(&mut self, path: &Path) {
        if !lock(&self.wanted).remove(path) {
            return;
        }
        let Some(folder) = path.parent() else {
            return;
        };
        let Some(count) = self.folders.get_mut(folder) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.folders.remove(folder);
            if let Some(watcher) = self.watcher.as_mut() {
                let _ = watcher.unwatch(folder);
            }
        }
    }

    /// The files whose presence may have changed since the last take, for
    /// the holder to look at; empty while nothing happened.
    pub fn take_news(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut *lock(&self.news))
    }

    /// The watcher, telling of each file asked after that was made,
    /// removed, or renamed, or whose folder was removed.
    fn start(&self) -> Option<RecommendedWatcher> {
        let (news, wanted) = (Arc::clone(&self.news), Arc::clone(&self.wanted));
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else {
                return;
            };
            if !is_presence_change(&event.kind) {
                return;
            }
            let found: Vec<PathBuf> = lock(&wanted)
                .iter()
                .filter(|file| {
                    event
                        .paths
                        .iter()
                        .any(|changed| changed == *file || file.parent() == Some(changed))
                })
                .cloned()
                .collect();
            if !found.is_empty() {
                lock(&news).extend(found);
                wake_window();
            }
        })
        .ok()
    }
}

impl std::fmt::Debug for PresenceWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresenceWatch")
            .field("folders", &self.folders)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for FileWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileWatch").finish_non_exhaustive()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `kind` may change whether a file is there: made, removed, or
/// renamed, never only written or read.
fn is_presence_change(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Any
            | EventKind::Create(_)
            | EventKind::Modify(ModifyKind::Name(_) | ModifyKind::Any)
            | EventKind::Other
            | EventKind::Remove(_)
    )
}

/// `mutex`'s value, taken back from a thread that panicked holding it.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether `kind` is a file being changed rather than only looked at.
/// Reading a watched file raises access events (git answering a status, the
/// app reloading its own settings), which would otherwise set off another
/// read: reloading the settings opens them, and taken as a change that
/// would reload them again, for ever. A close after a write is a real save,
/// and every other save still reports through a modify, create, or remove.
pub fn is_content_change(kind: &EventKind) -> bool {
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        EventKind::Any
        | EventKind::Create(_)
        | EventKind::Modify(_)
        | EventKind::Other
        | EventKind::Remove(_) => true,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use notify::event::{CreateKind, DataChange, ModifyKind, RemoveKind};

    use super::*;

    const PACE: Pace = Pace {
        lead: Duration::from_millis(150),
        max_wait: Duration::from_secs(2),
        quiet: Duration::from_millis(300),
    };

    #[test]
    fn test_a_file_watch_asks_nothing_while_quiet_and_sees_a_save_over_it() {
        let folder = std::env::temp_dir().join(format!("winter-file-watch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("watched.txt");
        std::fs::write(&file, "one").expect("file");
        let Some(mut watch) = FileWatch::start(&file) else {
            // A platform that cannot watch has nothing to test.
            let _ = std::fs::remove_dir_all(&folder);
            return;
        };
        assert_eq!(
            watch.next_look(Instant::now()),
            None,
            "quiet, nothing asked"
        );
        std::fs::write(folder.join("other.txt"), "x").expect("another file");
        // A save that writes a new file and renames it over the old one.
        let staged = folder.join("watched.txt.tmp");
        std::fs::write(&staged, "two").expect("staged");
        std::fs::rename(&staged, &file).expect("renamed over");
        let end = Instant::now() + Duration::from_secs(5);
        let mut seen = false;
        while Instant::now() < end && !seen {
            if watch
                .next_look(Instant::now())
                .is_some_and(|at| at <= Instant::now())
            {
                seen = watch.changed(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen, "the save over it was seen");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn test_a_file_watch_in_a_missing_folder_sees_the_folder_and_then_a_save() {
        let root = std::env::temp_dir().join(format!("winter-missing-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        let folder = root.join("a").join("b");
        let file = folder.join("watched.txt");
        let Some(mut watch) = FileWatch::start(&file) else {
            // A platform that cannot watch has nothing to test.
            let _ = std::fs::remove_dir_all(&root);
            return;
        };
        let wait_for_change = |watch: &mut FileWatch| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if watch
                    .next_look(Instant::now())
                    .is_some_and(|at| at <= Instant::now())
                    && watch.changed(Instant::now())
                {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        // Quiet while the folder is missing: the bug this guards against
        // reported a change on every look.
        assert_eq!(watch.next_look(Instant::now()), None, "nothing asked");
        assert!(!watch.changed(Instant::now()), "no change while missing");
        std::fs::create_dir_all(&folder).expect("folder made");
        assert!(wait_for_change(&mut watch), "the folder's making seen");
        std::fs::write(&file, "one").expect("file");
        assert!(wait_for_change(&mut watch), "a save in it seen");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_presence_watch_tells_nothing_of_writes_but_tells_a_removal() {
        let folder =
            std::env::temp_dir().join(format!("winter-presence-watch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("watched.txt");
        std::fs::write(&file, "one").expect("file");
        let mut watch = PresenceWatch::default();
        watch.watch(&file);
        std::fs::write(&file, "two").expect("written in place");
        std::fs::write(folder.join("other.txt"), "x").expect("another file");
        std::thread::sleep(Duration::from_millis(200));
        assert!(watch.take_news().is_empty(), "a write is no news");
        std::fs::remove_file(&file).expect("removed");
        let end = Instant::now() + Duration::from_secs(5);
        let mut news = Vec::new();
        while Instant::now() < end && news.is_empty() {
            news = watch.take_news();
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&folder);
        if watch.watcher.is_none() {
            // A platform that cannot watch has nothing to test.
            return;
        }
        assert_eq!(news, std::slice::from_ref(&file), "the removal told");
        watch.unwatch(&file);
        assert!(watch.folders.is_empty(), "its folder let go");
    }

    #[test]
    fn test_a_burst_is_read_after_its_lead_and_again_once_quiet() {
        let t0 = Instant::now();
        let mut debounce = Debounce::new(PACE);
        debounce.take_change(t0);
        assert!(!debounce.take_due(t0), "the write may not be done");
        assert!(!debounce.take_due(t0 + PACE.lead - Duration::from_millis(10)));
        assert!(debounce.take_due(t0 + PACE.lead));
        assert!(!debounce.take_due(t0 + PACE.lead), "read once");

        let later = t0 + PACE.lead + Duration::from_millis(50);
        debounce.take_change(later);
        assert!(!debounce.take_due(later + PACE.quiet / 2), "still busy");
        assert!(debounce.take_due(later + PACE.quiet));
    }

    #[test]
    fn test_a_burst_that_never_goes_quiet_is_still_read_every_so_often() {
        let t0 = Instant::now();
        let mut debounce = Debounce::new(PACE);
        debounce.take_change(t0);
        assert!(debounce.take_due(t0 + PACE.lead));
        let mut now = t0 + PACE.lead;
        let mut reads = 0;
        while now < t0 + PACE.lead + PACE.max_wait * 2 {
            now += PACE.quiet / 3;
            debounce.take_change(now);
            if debounce.take_due(now) {
                reads += 1;
            }
        }
        assert_eq!(reads, 2, "once per max wait, however busy");
    }

    #[test]
    fn test_a_change_long_after_the_last_burst_is_read_at_once_again() {
        let t0 = Instant::now();
        let mut debounce = Debounce::new(PACE);
        debounce.take_change(t0);
        assert!(debounce.take_due(t0 + PACE.lead));
        let much_later = t0 + Duration::from_secs(60);
        debounce.take_change(much_later);
        assert!(
            debounce.take_due(much_later + PACE.lead),
            "after the lead, not the quiet time"
        );
    }

    #[test]
    fn test_a_deferred_read_falls_due_again() {
        let t0 = Instant::now();
        let mut debounce = Debounce::new(PACE);
        debounce.take_change(t0);
        assert!(debounce.take_due(t0 + PACE.lead));
        assert_eq!(debounce.due_at(), None, "nothing left waiting");
        debounce.defer();
        assert!(debounce.due_at().is_some(), "the read is owed again");
    }

    #[test]
    fn test_reading_a_file_is_not_a_change_but_saving_one_is() {
        assert!(!is_content_change(&EventKind::Access(AccessKind::Open(
            AccessMode::Read
        ))));
        assert!(!is_content_change(&EventKind::Access(AccessKind::Read)));
        assert!(!is_content_change(&EventKind::Access(AccessKind::Close(
            AccessMode::Read
        ))));
        assert!(is_content_change(&EventKind::Access(AccessKind::Close(
            AccessMode::Write
        ))));
        assert!(is_content_change(&EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(is_content_change(&EventKind::Create(CreateKind::File)));
        assert!(is_content_change(&EventKind::Remove(RemoveKind::File)));
    }
}

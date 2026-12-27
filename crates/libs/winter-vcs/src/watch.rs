//! Noticing that a repository changed under the status view.
//!
//! The working tree is watched through the platform's file notifications
//! rather than read on a timer, and only where a change could alter the
//! status, since each directory watched costs a watch to set up and keep.
//! Git says where: a top-level directory it ignores is watched only in the
//! directories of the files tracked inside it (none, for most), a repository
//! of its own not at all, and the rest whole, but for what git ignores further
//! down, whose changes are dropped as they arrive, while the tree stays within
//! [`MAX_WATCHED_DIRS`], past which a directory too is watched only for its
//! tracked files. So a repository at `$HOME` that ignores everything but a
//! few dotfiles watches those few directories, not every one under home.
//! Directories that only ever hold build output are never watched, and inside
//! git's own directory only the files a status depends on count.
//!
//! Changes arrive in bursts (a checkout, a build, a save and its backup), and
//! a read per event would run git hundreds of times for one checkout. So a
//! burst is read twice at most: once just after it starts, which shows a save
//! or a commit at once, and once after it has gone quiet, which catches what
//! the first read was too early for. A burst that never goes quiet (a build,
//! a server writing a log) is read every so often all the same, and nothing is
//! read while git holds its index lock, half-way through writing. A change
//! inside git's own directory (a commit, a checkout, a fetch) asks for the
//! whole view to be read again; one in the working tree only for its status.
//! The watcher's thread wakes the window when there is news, so a quiet
//! repository costs nothing at all.
//!
//! One repository is watched once however many views follow it: every Git
//! view and every directory listing inside it subscribes to the same watch,
//! each with a pace of its own, since setting the watch up is the expensive
//! part. The watch stops when the last view following it goes.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::CreateKind;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use winter_base::wake::wake_window;
use winter_base::watch::{Debounce, Pace, is_content_change};
use winter_model::background::Background;

// ========================================================================
// Constants
// ========================================================================

/// How a repository waits a burst out: read soon after it starts, so git or
/// an editor has finished the write the change is part of, and again once
/// the tree has been quiet for longer than a build pauses between files.
const PACE: Pace = Pace {
    lead: Duration::from_millis(200),
    max_wait: Duration::from_secs(5),
    quiet: Duration::from_millis(750),
};

/// How often a read waiting on git's index lock looks again.
const LOCK_RECHECK: Duration = Duration::from_millis(100);

/// The lock git holds on its index while it writes it.
const INDEX_LOCK: &str = "index.lock";

/// Directories of build output and dependencies, never watched: their churn
/// says nothing about the repository and they are by far the costliest to
/// watch.
const IGNORED_DIRS: [&str; 14] = [
    "node_modules",
    "dist",
    "dist-electron",
    "out",
    "build",
    "release",
    "target",
    ".venv",
    "__pycache__",
    ".next",
    ".turbo",
    "coverage",
    ".cache",
    "bower_components",
];

/// The files directly in git's directory that a status depends on: staging,
/// the checked-out branch, work in progress, and what a fetch brought.
const GIT_FILES: [&str; 5] = ["index", "HEAD", "ORIG_HEAD", "MERGE_HEAD", "FETCH_HEAD"];

/// Git's own file of packed references, and the directory of loose ones.
const PACKED_REFS: &str = "packed-refs";
const REFS_DIR: &str = "refs";

/// The file git reads a directory's ignore rules from.
const IGNORE_FILE: &str = ".gitignore";

/// What git calls its directory inside a working tree.
const GIT_DIR: &str = ".git";

/// The suffix of the lock files git writes while it updates something.
const LOCK_SUFFIX: &str = ".lock";

/// The thread a watch is set up on, and planned again on.
const WATCH_THREAD: &str = "winter git watch";

/// The most directories a repository's watch covers whole. Past it, a
/// top-level directory is watched only where files are tracked, so a huge
/// tree costs a bounded walk once rather than a watch on every directory.
const MAX_WATCHED_DIRS: usize = 4096;

/// What git runs with here: never rewriting the index, never asking for a
/// password, and in plain words.
const GIT_ENV: [(&str, &str); 3] = [
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("LC_ALL", "C"),
];

// ========================================================================
// Data Structures
// ========================================================================

/// What a change asks to be read again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Read {
    /// The whole view: a commit, a checkout, a fetch, a stash changed what
    /// git holds, not only the files.
    Full,
    /// Only the working tree's status: files changed, nothing git holds did.
    Status,
}

/// The changes being waited out, and whether any was inside git's
/// directory.
#[derive(Clone, Copy, Debug)]
struct Changes {
    debounce: Debounce,
    /// Whether a change waiting to be read was inside git's directory.
    git: bool,
}

/// One view following a repository's watch: its own changes waiting to be
/// read, over the watch every view of the repository shares.
pub struct TreeWatch {
    /// The changes being waited out, if any.
    changes: Changes,
    /// One per change, saying whether it was inside git's directory.
    events: mpsc::Receiver<bool>,
    /// Set by the watcher's thread when it sends a change, so the view asks
    /// to look without draining the channel to find out.
    news: Arc<AtomicBool>,
    /// The watch itself, kept running while any view follows it.
    repo: Arc<RepoWatch>,
}

/// The watch over one repository every view of it shares: the platform's
/// watcher, and the views it tells of each change.
struct RepoWatch {
    /// What the watcher's thread drops changes by, as last planned.
    filter: Arc<RwLock<Filter>>,
    git_dir: PathBuf,
    /// Whether a plan is being made again on a thread of its own.
    planning: AtomicBool,
    root: PathBuf,
    /// Set by the watcher's thread on a change the plan has not placed (a
    /// new top-level name, a new directory, new ignore rules), so the next
    /// look plans again.
    stale: Arc<AtomicBool>,
    /// The views following the watch, each told of every change.
    subscribers: Arc<Mutex<Vec<Subscriber>>>,
    /// Directories under a watch, and whether with all below them.
    watched: Mutex<HashSet<(PathBuf, bool)>>,
    /// Kept alive: dropping it stops the notifications.
    watcher: Mutex<RecommendedWatcher>,
}

/// What a change in the working tree is judged by, from the plan: which
/// paths say nothing, and where only tracked files count.
#[derive(Debug, Default)]
struct Filter {
    /// What git ignores at any depth, a directory standing for everything in
    /// it: ones holding a tracked file are never here.
    ignored: HashSet<PathBuf>,
    /// Every top-level name the plan placed.
    known: HashSet<OsString>,
    /// Top-level names whose changes never alter the status: ignored with no
    /// file tracked inside, or a repository of their own.
    quiet: HashSet<OsString>,
    /// The tracked files under the names in `tracked_only`, which alone
    /// count there.
    tracked: HashSet<PathBuf>,
    /// Top-level names watched only for the files tracked inside them.
    tracked_only: HashSet<OsString>,
}

/// Where to watch a working tree, as git sees it.
#[derive(Debug, Default)]
struct Plan {
    /// Directories watched alone, each holding a tracked file.
    dirs: Vec<PathBuf>,
    filter: Filter,
    /// Top-level directories watched with everything under them.
    trees: Vec<PathBuf>,
}

/// Where the watch tells one view of a change.
struct Subscriber {
    events: mpsc::Sender<bool>,
    news: Arc<AtomicBool>,
}

impl std::fmt::Debug for TreeWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TreeWatch")
            .field("root", &self.repo.root)
            .finish_non_exhaustive()
    }
}

// ========================================================================
// Statics
// ========================================================================

/// The watches running, by the repository root they watch: held weakly, so
/// a watch no view follows stops.
static REPOS: LazyLock<Mutex<HashMap<PathBuf, Weak<RepoWatch>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// ========================================================================
// Free functions
// ========================================================================

/// Whether a change at `path` could alter what the view shows, as `filter`
/// judges the working tree.
fn matters(path: &Path, root: &Path, git_dir: &Path, filter: &Filter) -> bool {
    if let Ok(inside) = path.strip_prefix(git_dir) {
        return git_change_matters(inside);
    }
    // The same directory under a different name is not git's, so only the
    // first component of a path says whether it is build output.
    let Some(top) = top_name(path, root) else {
        return path.starts_with(root);
    };
    if top == GIT_DIR || top.to_str().is_some_and(|top| IGNORED_DIRS.contains(&top)) {
        return false;
    }
    if filter.quiet.contains(top) {
        return false;
    }
    match filter.tracked_only.contains(top) {
        true => filter.tracked.contains(path),
        false => !is_ignored(path, root, filter),
    }
}

/// Whether git ignores `path`, or a directory it is in under `root`.
fn is_ignored(path: &Path, root: &Path, filter: &Filter) -> bool {
    path.ancestors()
        .take_while(|above| *above != root)
        .any(|above| filter.ignored.contains(above))
}

/// Whether a change of `kind` at `path`, one that matters, may leave the plan
/// out of date: a directory git may ignore, or new rules for what it does.
fn is_unplaced(kind: &EventKind, path: &Path) -> bool {
    matches!(kind, EventKind::Create(CreateKind::Folder))
        || path.file_name().is_some_and(|name| name == IGNORE_FILE)
}

/// The first component of `path` under `root`, if it is under it and below.
fn top_name<'a>(path: &'a Path, root: &Path) -> Option<&'a OsStr> {
    let inside = path.strip_prefix(root).ok()?;
    Some(inside.components().next()?.as_os_str())
}

/// Whether a change at `inside` (relative to git's directory) bears on a
/// status: the handful of files it is made of, and any loose reference.
fn git_change_matters(inside: &Path) -> bool {
    let name = inside.file_name().and_then(|name| name.to_str());
    if name.is_some_and(|name| name.ends_with(LOCK_SUFFIX)) {
        return false;
    }
    if inside.components().count() == 1 {
        return name.is_some_and(|name| GIT_FILES.contains(&name) || name == PACKED_REFS);
    }
    inside.starts_with(REFS_DIR)
}

/// What `git` with `args` prints in `root`, fed `input`; `None` when it
/// cannot run or fails.
fn git_output(root: &Path, args: &[&str], input: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut command = winter_base::process::command("git");
    command
        .args(args)
        .current_dir(root)
        .envs(GIT_ENV)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(input).ok()?;
    }
    let output = child.wait_with_output().ok()?;
    // `check-ignore` says "none ignored" with exit code 1.
    matches!(output.status.code(), Some(0 | 1)).then_some(output.stdout)
}

/// The paths a `-z` listing holds.
fn nul_separated(bytes: &[u8]) -> impl Iterator<Item = OsString> + '_ {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(os_string)
}

/// A name as git prints it: its bytes on Unix, UTF-8 elsewhere.
#[cfg(unix)]
fn os_string(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    OsStr::from_bytes(bytes).to_os_string()
}

/// A name as git prints it: its bytes on Unix, UTF-8 elsewhere.
#[cfg(not(unix))]
fn os_string(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

/// A name as git reads it: its bytes on Unix, UTF-8 elsewhere.
#[cfg(unix)]
fn name_bytes(name: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    name.as_bytes().to_vec()
}

/// A name as git reads it: its bytes on Unix, UTF-8 elsewhere.
#[cfg(not(unix))]
fn name_bytes(name: &OsStr) -> Vec<u8> {
    name.to_string_lossy().into_owned().into_bytes()
}

/// How many directories `dir` holds, itself included, or `None` past `limit`:
/// a walk that stops as soon as the answer is "too many".
fn count_dirs(dir: &Path, limit: usize) -> Option<usize> {
    let mut count = 1;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                count += 1;
                if count > limit {
                    return None;
                }
                stack.push(entry.path());
            }
        }
    }
    Some(count)
}

// ========================================================================
// Plan
// ========================================================================

impl Plan {
    /// Where to watch the working tree at `root`, asking git what it
    /// tracks and ignores there (see the module's own documentation).
    fn make(root: &Path) -> Self {
        let listed = git_output(root, &["ls-files", "-z"], None).unwrap_or_default();
        let tracked: Vec<OsString> = nul_separated(&listed).collect();
        let tracked_tops: HashSet<&OsStr> = tracked
            .iter()
            .filter_map(|path| Path::new(path).components().next())
            .map(|top| top.as_os_str())
            .collect();
        let Ok(entries) = std::fs::read_dir(root) else {
            return Self::default();
        };
        let entries: Vec<(OsString, bool)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != GIT_DIR)
            .map(|entry| {
                let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                (entry.file_name(), is_dir)
            })
            .collect();
        let ignored = ignored_names(root, &entries);

        let mut plan = Self::default();
        plan.filter.ignored = ignored_paths(root);
        let mut budget = MAX_WATCHED_DIRS;
        for (name, is_dir) in entries {
            let path = root.join(&name);
            plan.filter.known.insert(name.clone());
            let has_tracked = tracked_tops.contains(name.as_os_str());
            let is_build_output = name
                .to_str()
                .is_some_and(|name| IGNORED_DIRS.contains(&name));
            let own_repo = is_dir && path.join(GIT_DIR).exists();
            if own_repo || ((ignored.contains(&name) || is_build_output) && !has_tracked) {
                plan.filter.quiet.insert(name);
                continue;
            }
            if !is_dir {
                continue;
            }
            let whole = !ignored.contains(&name) && !is_build_output;
            match whole.then(|| count_dirs(&path, budget)).flatten() {
                Some(count) => {
                    budget -= count;
                    plan.trees.push(path);
                }
                None => {
                    plan.filter.tracked_only.insert(name);
                }
            }
        }

        let mut dirs = HashSet::new();
        for path in &tracked {
            let top = Path::new(path)
                .components()
                .next()
                .map(|top| top.as_os_str());
            if !top.is_some_and(|top| plan.filter.tracked_only.contains(top)) {
                continue;
            }
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                dirs.insert(parent.to_path_buf());
            }
            plan.filter.tracked.insert(path);
        }
        plan.dirs = dirs.into_iter().collect();
        plan
    }
}

/// Which of `entries` (each a name directly under `root`, and whether a
/// directory) git's rules ignore, asked in one call; none when git cannot
/// say. Asked of the rules alone, not the index, since git never calls a
/// directory holding a tracked file ignored, and a dotfiles repository's
/// `.config` is just that.
fn ignored_names(root: &Path, entries: &[(OsString, bool)]) -> HashSet<OsString> {
    let mut input = Vec::new();
    for (name, is_dir) in entries {
        input.extend(name_bytes(name));
        // A trailing slash, so a pattern only for directories (`build/`)
        // matches.
        if *is_dir {
            input.push(b'/');
        }
        input.push(0);
    }
    let answer = git_output(
        root,
        &["check-ignore", "--no-index", "-z", "--stdin"],
        Some(&input),
    )
    .unwrap_or_default();
    nul_separated(&answer)
        .map(|name| {
            let bytes = name_bytes(&name);
            os_string(bytes.strip_suffix(b"/").unwrap_or(&bytes))
        })
        .collect()
}

/// What git ignores under `root` at any depth, a directory ignored whole
/// given once rather than walked; none when git cannot say.
fn ignored_paths(root: &Path) -> HashSet<PathBuf> {
    let listed = git_output(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
        None,
    )
    .unwrap_or_default();
    // Joined by components, which drops a directory's trailing slash.
    nul_separated(&listed)
        .map(|path| root.join(path).components().collect())
        .collect()
}

// ========================================================================
// Changes
// ========================================================================

impl Changes {
    /// Nothing waited on yet.
    fn new() -> Self {
        Self {
            debounce: Debounce::new(PACE),
            git: false,
        }
    }

    /// Take in a change that arrived at `now`, inside git's directory when
    /// `in_git`.
    fn take_change(&mut self, now: Instant, in_git: bool) {
        self.debounce.take_change(now);
        self.git |= in_git;
    }

    /// What to read at `now`, if anything, noting it read. Nothing is read
    /// while git holds its lock (`locked`), unless the burst has waited as
    /// long as it may: a lock left behind by a crash must not freeze the
    /// view.
    fn decide(&mut self, now: Instant, locked: bool) -> Option<Read> {
        if !self.debounce.is_due(now) || (locked && !self.debounce.is_overdue(now)) {
            return None;
        }
        self.debounce.mark_read(now);
        let read = match self.git {
            true => Read::Full,
            false => Read::Status,
        };
        self.git = false;
        Some(read)
    }
}

// ========================================================================
// RepoWatch
// ========================================================================

impl RepoWatch {
    /// Start watching the repository at `root`, whose own files are in
    /// `git_dir`, telling no view yet. `None` when the platform cannot be
    /// watched.
    fn start(root: &Path, git_dir: &Path) -> Option<Self> {
        let subscribers: Arc<Mutex<Vec<Subscriber>>> = Arc::new(Mutex::new(Vec::new()));
        let filter: Arc<RwLock<Filter>> = Arc::default();
        let stale = Arc::new(AtomicBool::new(false));
        let (told, judged, unplaced) = (
            Arc::clone(&subscribers),
            Arc::clone(&filter),
            Arc::clone(&stale),
        );
        let (watch_root, watch_git) = (root.to_path_buf(), git_dir.to_path_buf());
        let handler = move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else {
                return;
            };
            if !is_content_change(&event.kind) {
                return;
            }
            let (any, in_git) = {
                let Ok(filter) = judged.read() else {
                    return;
                };
                let mut any = false;
                let mut in_git = false;
                for path in &event.paths {
                    if top_name(path, &watch_root).is_some_and(|top| !filter.known.contains(top))
                        && !path.starts_with(&watch_git)
                    {
                        unplaced.store(true, Ordering::Release);
                    }
                    if matters(path, &watch_root, &watch_git, &filter) {
                        any = true;
                        if is_unplaced(&event.kind, path) {
                            unplaced.store(true, Ordering::Release);
                        }
                        in_git |= path.starts_with(&watch_git);
                    }
                }
                (any, in_git)
            };
            if !any {
                return;
            }
            let Ok(mut subscribers) = told.lock() else {
                return;
            };
            // A view gone has dropped its end, and is told no more.
            subscribers.retain(|subscriber| subscriber.events.send(in_git).is_ok());
            for subscriber in subscribers.iter() {
                subscriber.news.store(true, Ordering::Release);
            }
            if !subscribers.is_empty() {
                wake_window();
            }
        };
        // Git never follows a link out of the tree, so neither does the watch.
        let mut watcher =
            RecommendedWatcher::new(handler, Config::default().with_follow_symlinks(false)).ok()?;

        // The top level of the tree for files and for directories appearing,
        // and git's files; the rest as planned.
        watcher.watch(root, RecursiveMode::NonRecursive).ok()?;
        watcher.watch(git_dir, RecursiveMode::NonRecursive).ok()?;
        let _ = watcher.watch(&git_dir.join(REFS_DIR), RecursiveMode::Recursive);
        let repo = Self {
            filter,
            git_dir: git_dir.to_path_buf(),
            planning: AtomicBool::new(false),
            root: root.to_path_buf(),
            stale,
            subscribers,
            watched: Mutex::new(HashSet::new()),
            watcher: Mutex::new(watcher),
        };
        repo.plan();
        Some(repo)
    }

    /// A new view following the watch, told of every change from now on.
    fn subscribe(self: &Arc<Self>) -> TreeWatch {
        let (tx, events) = mpsc::channel();
        let news = Arc::new(AtomicBool::new(false));
        if let Ok(mut subscribers) = self.subscribers.lock() {
            subscribers.push(Subscriber {
                events: tx,
                news: Arc::clone(&news),
            });
        }
        TreeWatch {
            changes: Changes::new(),
            events,
            news,
            repo: Arc::clone(self),
        }
    }

    /// Plan where to watch and put a watch on what the plan adds: what git
    /// tracks or ignores may have changed, or a top-level name appeared.
    /// Watches are only added, never taken off, until the watch stops.
    fn plan(&self) {
        let plan = Plan::make(&self.root);
        if let (Ok(mut watched), Ok(mut watcher)) = (self.watched.lock(), self.watcher.lock()) {
            let wanted = plan
                .trees
                .iter()
                .map(|tree| (tree, RecursiveMode::Recursive))
                .chain(
                    plan.dirs
                        .iter()
                        .map(|dir| (dir, RecursiveMode::NonRecursive)),
                );
            for (path, mode) in wanted {
                let key = (path.clone(), mode == RecursiveMode::Recursive);
                if !watched.contains(&key) && watcher.watch(path, mode).is_ok() {
                    watched.insert(key);
                }
            }
        }
        if let Ok(mut filter) = self.filter.write() {
            *filter = plan.filter;
        }
    }

    /// [`Self::plan`] on a thread of its own, since it runs git and may walk
    /// a large tree. While a plan is already being made, the next look asks
    /// again, since that one may have missed the change.
    fn plan_in_background(self: &Arc<Self>) {
        if self.planning.swap(true, Ordering::AcqRel) {
            self.stale.store(true, Ordering::Release);
            return;
        }
        let repo = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name(WATCH_THREAD.to_string())
            .spawn(move || {
                repo.plan();
                repo.planning.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.planning.store(false, Ordering::Release);
        }
    }
}

// ========================================================================
// TreeWatch
// ========================================================================

impl TreeWatch {
    /// Follow the repository at `root`, whose own files are in `git_dir`:
    /// the watch already running on it if a view follows one, else a new
    /// one. `None` when the platform cannot be watched, which leaves the view
    /// read again only when asked.
    pub fn start(root: &Path, git_dir: Option<&Path>) -> Option<Self> {
        let git_dir = git_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| root.join(GIT_DIR));
        if let Some(repo) = running(root) {
            return Some(repo.subscribe());
        }
        // Set up outside the registry's lock, since it can take seconds; a
        // watch another view set up meanwhile is the one kept.
        let started = Arc::new(RepoWatch::start(root, &git_dir)?);
        let mut repos = REPOS.lock().ok()?;
        let repo = match repos.get(root).and_then(Weak::upgrade) {
            Some(already) => already,
            None => {
                repos.insert(root.to_path_buf(), Arc::downgrade(&started));
                started
            }
        };
        Some(repo.subscribe())
    }

    /// [`Self::start`] on a thread of its own. Adding a recursive watch walks
    /// every directory under it, which in a large tree (a monorepo, a
    /// repository at `$HOME`) takes seconds the window must not spend
    /// frozen. The thread wakes the window once it has answered.
    pub fn start_in_background(
        root: &Path,
        git_dir: Option<&Path>,
    ) -> Background<Option<TreeWatch>> {
        let (root, git_dir) = (root.to_path_buf(), git_dir.map(Path::to_path_buf));
        Background::start(WATCH_THREAD, move |_| {
            Self::start(&root, git_dir.as_deref())
        })
    }

    /// The repository root the watch is over.
    pub fn root(&self) -> &Path {
        &self.repo.root
    }

    /// When the view should next call [`Self::changed`]: at once when the
    /// watcher has news, when a burst's next read falls due, and never while
    /// nothing has changed, since the watcher wakes the window itself.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        if self.news.load(Ordering::Acquire) {
            return Some(now);
        }
        let due = self.changes.debounce.due_at()?;
        if self.locked() && !self.changes.debounce.is_overdue(now) {
            return Some(now + LOCK_RECHECK);
        }
        Some(due)
    }

    /// What should be read again now, if anything: the changes that arrived
    /// since the last call are taken in, and a read falls due as the burst
    /// they belong to says (see the module's own documentation).
    pub fn changed(&mut self, now: Instant) -> Option<Read> {
        // Cleared before the channel is read, so a change sent while it is
        // being read leaves the flag set for the next look.
        self.news.store(false, Ordering::Release);
        let mut in_git_any = false;
        while let Ok(in_git) = self.events.try_recv() {
            in_git_any |= in_git;
            self.changes.take_change(now, in_git);
        }
        // What git tracks may have changed with its index, and a new
        // top-level name has yet to be placed.
        if in_git_any || self.repo.stale.swap(false, Ordering::AcqRel) {
            self.repo.plan_in_background();
        }
        let locked = self.locked();
        self.changes.decide(now, locked)
    }

    /// Whether git is half-way through writing its index.
    fn locked(&self) -> bool {
        self.repo.git_dir.join(INDEX_LOCK).exists()
    }
}

/// The watch running on the repository at `root`, if a view follows one.
fn running(root: &Path) -> Option<Arc<RepoWatch>> {
    let mut repos = REPOS.lock().ok()?;
    match repos.get(root).and_then(Weak::upgrade) {
        Some(repo) => Some(repo),
        None => {
            // The watch stopped once its last view went.
            repos.remove(root);
            None
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/repo";
    const GIT: &str = "/repo/.git";

    fn matters_at(path: &str) -> bool {
        matters(
            Path::new(path),
            Path::new(ROOT),
            Path::new(GIT),
            &Filter::default(),
        )
    }

    #[test]
    fn test_source_edits_matter_and_build_output_does_not() {
        assert!(matters_at("/repo/src/main.rs"));
        assert!(matters_at("/repo/README.md"));
        assert!(!matters_at("/repo/target/debug/winter"));
        assert!(!matters_at("/repo/node_modules/a/index.js"));
        assert!(
            matters_at("/repo/src/target/x.rs"),
            "only a top-level directory is build output"
        );
    }

    #[test]
    fn test_inside_git_only_the_files_a_status_reads_matter() {
        assert!(matters_at("/repo/.git/index"));
        assert!(matters_at("/repo/.git/HEAD"));
        assert!(matters_at("/repo/.git/refs/remotes/origin/main"));
        assert!(matters_at("/repo/.git/packed-refs"));
        assert!(!matters_at("/repo/.git/index.lock"));
        assert!(!matters_at("/repo/.git/objects/ab/cdef"));
        assert!(!matters_at("/repo/.git/logs/HEAD"));
        assert!(!matters_at("/repo/.git/refs/heads/main.lock"));
    }

    #[test]
    fn test_a_worktrees_git_directory_outside_the_tree_still_counts() {
        let inside = matters(
            Path::new("/main/.git/worktrees/w/index"),
            Path::new("/work/w"),
            Path::new("/main/.git/worktrees/w"),
            &Filter::default(),
        );
        assert!(inside);
    }

    const LEAD: Duration = PACE.lead;
    const MAX_WAIT: Duration = PACE.max_wait;
    const QUIET: Duration = PACE.quiet;

    /// A burst opened at `start` by a change inside git when `git`.
    fn burst_at(start: Instant, git: bool) -> Changes {
        let mut changes = Changes::new();
        changes.take_change(start, git);
        changes
    }

    #[test]
    fn test_a_change_is_read_just_after_it_starts_not_seconds_later() {
        let start = Instant::now();
        let mut burst = burst_at(start, false);
        assert_eq!(
            burst.decide(start, false),
            None,
            "the write may not be done"
        );
        assert_eq!(burst.decide(start + LEAD, false), Some(Read::Status));
        assert_eq!(burst.decide(start + LEAD * 2, false), None, "read once");
    }

    #[test]
    fn test_changes_after_the_first_read_are_read_once_they_go_quiet() {
        let start = Instant::now();
        let mut burst = burst_at(start, false);
        burst.decide(start + LEAD, false);
        let later = start + LEAD + Duration::from_millis(100);
        burst.take_change(later, true);
        assert_eq!(burst.decide(later + QUIET / 2, false), None, "still busy");
        assert_eq!(
            burst.decide(later + QUIET, false),
            Some(Read::Full),
            "a change inside git asks for everything"
        );
    }

    #[test]
    fn test_a_burst_that_never_goes_quiet_is_still_read_every_so_often() {
        let start = Instant::now();
        let mut burst = burst_at(start, false);
        burst.decide(start + LEAD, false);
        let mut now = start + LEAD;
        let mut reads = 0;
        while now < start + LEAD + MAX_WAIT * 2 {
            now += QUIET / 3;
            burst.take_change(now, false);
            if burst.decide(now, false).is_some() {
                reads += 1;
            }
        }
        assert_eq!(reads, 2, "once per MAX_WAIT, however busy");
    }

    #[test]
    fn test_nothing_is_read_while_git_holds_its_lock_unless_it_is_left_behind() {
        let start = Instant::now();
        let mut burst = burst_at(start, true);
        assert_eq!(burst.decide(start + LEAD, true), None, "mid-write");
        assert_eq!(burst.decide(start + LEAD, false), Some(Read::Full));

        let mut stale = burst_at(start, true);
        assert_eq!(
            stale.decide(start + MAX_WAIT, true),
            Some(Read::Full),
            "a lock a crash left must not freeze the view"
        );
    }

    #[test]
    fn test_a_change_long_after_the_last_burst_starts_a_new_one() {
        let start = Instant::now();
        let mut burst = burst_at(start, false);
        burst.decide(start + LEAD, false);
        let much_later = start + Duration::from_secs(60);
        burst.take_change(much_later, false);
        assert_eq!(
            burst.decide(much_later + LEAD, false),
            Some(Read::Status),
            "read at once again, not after the quiet time"
        );
    }

    /// A repository at a fresh temporary `name`, with `git` run in it.
    fn real_repo(name: &str) -> (PathBuf, impl Fn(&[&str])) {
        let dir = std::env::temp_dir().join(format!("winter-plan-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let at = dir.clone();
        let git = move |args: &[&str]| {
            let ran = std::process::Command::new("git")
                .args(args)
                .current_dir(&at)
                .output()
                .expect("git runs");
            assert!(ran.status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        (dir, git)
    }

    #[test]
    fn test_a_repository_that_ignores_everything_watches_only_where_files_are_tracked() {
        let (dir, git) = real_repo("dotfiles");
        std::fs::write(dir.join(".gitignore"), "*\n").expect("write");
        std::fs::create_dir_all(dir.join(".config/app")).expect("mkdir");
        std::fs::write(dir.join(".config/app/rc"), "set\n").expect("write");
        std::fs::create_dir_all(dir.join(".config/browser/cache/a")).expect("mkdir");
        std::fs::create_dir_all(dir.join("Downloads/deep/er")).expect("mkdir");
        std::fs::write(dir.join(".history"), "ls\n").expect("write");
        std::fs::create_dir_all(dir.join("project/.git")).expect("mkdir");
        git(&["add", "-f", ".gitignore", ".config/app/rc"]);

        let plan = Plan::make(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            plan.trees.is_empty(),
            "nothing watched whole: {:?}",
            plan.trees
        );
        assert_eq!(
            plan.dirs,
            [dir.join(".config/app")],
            "the tracked file's directory alone"
        );
        let filter = &plan.filter;
        let at = |path: &str| matters(&dir.join(path), &dir, &dir.join(".git"), filter);
        assert!(at(".config/app/rc"), "a tracked file");
        assert!(at(".gitignore"), "a tracked file at the top");
        assert!(!at(".config/app/cache.db"), "ignored beside it");
        assert!(
            !at(".config/browser/cache/a/x"),
            "ignored under a tracked top"
        );
        assert!(!at(".history"), "an ignored file at the top");
        assert!(!at("Downloads/deep/er/x"), "an ignored directory");
        assert!(!at("project/src.rs"), "a repository of its own");
        assert!(at("new-name"), "a name not yet placed is read, then placed");
    }

    #[test]
    fn test_a_project_watches_its_sources_whole_and_not_what_it_ignores() {
        let (dir, git) = real_repo("project");
        std::fs::write(dir.join(".gitignore"), "logs/\n").expect("write");
        std::fs::create_dir_all(dir.join("src/nested")).expect("mkdir");
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").expect("write");
        std::fs::create_dir_all(dir.join("logs")).expect("mkdir");
        std::fs::create_dir_all(dir.join("target/debug")).expect("mkdir");
        git(&["add", ".gitignore", "src/main.rs"]);

        let plan = Plan::make(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            plan.trees,
            [dir.join("src")],
            "sources whole, new files and all"
        );
        assert!(plan.dirs.is_empty());
        let filter = &plan.filter;
        let at = |path: &str| matters(&dir.join(path), &dir, &dir.join(".git"), filter);
        assert!(
            at("src/nested/new.rs"),
            "an untracked file in the sources counts"
        );
        assert!(!at("logs/today.log"));
        assert!(!at("target/debug/winter"));
    }

    #[test]
    fn test_what_git_ignores_inside_a_watched_directory_does_not_matter() {
        // A program writing constantly to an ignored directory beside
        // tracked files had the status read again for as long as it ran.
        let (dir, git) = real_repo("nested");
        std::fs::write(dir.join(".gitignore"), "/fuzz/corpus\n*.log\n").expect("write");
        std::fs::create_dir_all(dir.join("fuzz/corpus/open")).expect("mkdir");
        std::fs::write(dir.join("fuzz/corpus/open/a"), "a").expect("write");
        std::fs::write(dir.join("fuzz/run.log"), "a").expect("write");
        std::fs::write(dir.join("fuzz/main.rs"), "fn main() {}\n").expect("write");
        git(&["add", ".gitignore", "fuzz/main.rs"]);

        let plan = Plan::make(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let at = |path: &str| matters(&dir.join(path), &dir, &dir.join(".git"), &plan.filter);
        assert!(at("fuzz/main.rs"));
        assert!(at("fuzz/new.rs"), "untracked, and not ignored");
        assert!(!at("fuzz/corpus/open/b"), "new in an ignored directory");
        assert!(!at("fuzz/run.log"), "an ignored file");
    }

    #[test]
    fn test_new_ignore_rules_and_directories_are_planned_for_again() {
        let folder = EventKind::Create(CreateKind::Folder);
        let file = EventKind::Create(CreateKind::File);
        assert!(is_unplaced(&folder, Path::new("/repo/src/node_modules")));
        assert!(is_unplaced(&file, Path::new("/repo/src/.gitignore")));
        assert!(!is_unplaced(&file, Path::new("/repo/src/main.rs")));
    }

    #[test]
    fn test_counting_directories_stops_once_past_the_limit() {
        let dir = std::env::temp_dir().join(format!("winter-plan-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a/b")).expect("mkdir");
        std::fs::create_dir_all(dir.join("c")).expect("mkdir");
        let (fits, past) = (count_dirs(&dir, 4), count_dirs(&dir, 3));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(fits, Some(4), "itself, a, a/b, and c");
        assert_eq!(past, None);
    }

    #[test]
    fn test_a_write_on_disk_reaches_the_view_as_news() {
        let dir = std::env::temp_dir().join(format!(
            "winter-treewatch-test-{:?}",
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).expect("git dir");
        std::fs::create_dir_all(dir.join("src")).expect("src");
        let mut watch = TreeWatch::start(&dir, None).expect("watch starts");
        let idle = Instant::now();
        assert_eq!(watch.next_look(idle), None, "a quiet tree asks for nothing");
        // Let the platform start observing before the first write.
        std::thread::sleep(Duration::from_millis(150));

        std::fs::write(dir.join("src").join("a.rs"), "fn a() {}").expect("write");
        std::thread::sleep(Duration::from_millis(300));

        let now = Instant::now();
        assert_eq!(watch.next_look(now), Some(now), "news: look at once");
        assert_eq!(watch.changed(now), None, "too soon after the write");
        assert_eq!(watch.changed(now + LEAD), Some(Read::Status));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scratch repository: a working tree with a `.git` directory, under a
    /// directory named for `name`.
    fn scratch_repo(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("winter-git-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(GIT_DIR).join(REFS_DIR)).expect("a scratch repository");
        std::fs::create_dir_all(root.join("src")).expect("a directory to watch");
        root
    }

    /// Look at `watch` until it asks for a read, for as long as a burst can
    /// take to be read and the platform to tell of it.
    fn wait_for_read(watch: &mut TreeWatch) -> Option<Read> {
        let deadline = Instant::now() + MAX_WAIT + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Some(read) = watch.changed(Instant::now()) {
                return Some(read);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn test_every_view_of_a_repository_shares_one_watch_and_is_told_of_each_change() {
        let root = scratch_repo("shared");
        let mut first = TreeWatch::start(&root, None).expect("the platform watches");
        let mut second = TreeWatch::start(&root, None).expect("the platform watches");
        assert!(Arc::ptr_eq(&first.repo, &second.repo), "set up once");
        std::fs::write(root.join("src").join("main.rs"), "fn main() {}").expect("a change");
        assert_eq!(wait_for_read(&mut first), Some(Read::Status));
        assert_eq!(
            wait_for_read(&mut second),
            Some(Read::Status),
            "the second view is told too"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_watch_stops_once_its_last_view_goes() {
        let root = scratch_repo("stops");
        let watch = TreeWatch::start(&root, None).expect("the platform watches");
        let weak = Arc::downgrade(&watch.repo);
        drop(watch);
        assert!(weak.upgrade().is_none(), "nothing keeps it running");
        assert!(running(&root).is_none());
        let again = TreeWatch::start(&root, None).expect("a new watch starts");
        assert_eq!(again.root(), root.as_path());
        let _ = std::fs::remove_dir_all(&root);
    }
}

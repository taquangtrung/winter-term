//! One repository a listing shows files of: the one the listing is in, or
//! one unfolded in it. Each is asked for its own status and watched on its
//! own, since git says nothing of a repository inside another.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use winter_model::editor::{CommandRequest, EditorOutcome, Freshness, JobRequest, ShownWatch};
use winter_vcs::watch::TreeWatch;

use super::vcs::{self, GitMarks};

// ========================================================================
// Constants
// ========================================================================

/// How long after a failed status git is asked again, doubling with each
/// failure in a row up to the most, so git caught part-way through a
/// rebase or a checkout is read again once it is done, and one that keeps
/// failing is not asked every tick.
const GIT_RETRY: Duration = Duration::from_secs(1);
const GIT_RETRY_MOST: Duration = Duration::from_secs(30);

// ========================================================================
// Data Structures
// ========================================================================

/// What is known of the repository holding one directory, and when to ask
/// again.
#[derive(Debug)]
pub(super) struct Repo {
    /// The directory git is asked in.
    dir: PathBuf,
    /// When to ask git again what has changed.
    pub(super) due: Option<Instant>,
    /// How many statuses in a row have failed, which the next retry waits
    /// longer for.
    pub(super) failures: u32,
    /// Carried by what git is asked, so an answer about a directory no
    /// longer shown is told apart.
    id: u64,
    /// What git says about each changed path.
    pub(super) marks: GitMarks,
    /// The root git reports paths against, once it has said.
    pub(super) top: Option<PathBuf>,
    /// The watch, shared with every view of the repository, set up off the
    /// window's thread and kept while shown: a commit, a stage, or an edit
    /// anywhere in the tree reads the marks again, not only one in a
    /// directory the listing shows.
    pub(super) watch: ShownWatch<TreeWatch>,
}

// ========================================================================
// Repo
// ========================================================================

impl Repo {
    /// The repository holding `dir`, known by `id`: nothing is asked until
    /// it is due.
    pub(super) fn new(dir: PathBuf, id: u64) -> Self {
        Self {
            dir,
            due: None,
            failures: 0,
            id,
            marks: GitMarks::default(),
            top: None,
            watch: ShownWatch::new(),
        }
    }

    /// The directory git is asked in.
    pub(super) fn dir(&self) -> &Path {
        &self.dir
    }

    /// What its requests carry, and so their answers.
    pub(super) fn id(&self) -> u64 {
        self.id
    }

    /// Ask in `dir` from now on, as `id`. The marks and the watch stay until
    /// git answers, as the new directory is often in the same repository.
    pub(super) fn move_to(&mut self, dir: PathBuf, id: u64) {
        self.dir = dir;
        self.id = id;
    }

    /// Ask git again at the next tick.
    pub(super) fn ask_soon(&mut self) {
        self.due = Some(Instant::now());
    }

    /// The first of the two refresh commands, where one is due by `now`.
    pub(super) fn take_due(&mut self, now: Instant) -> Option<EditorOutcome> {
        self.due.take_if(|due| *due <= now)?;
        Some(self.job(vcs::root_request(&self.dir)))
    }

    /// When to tick next: for a question due, for news from the watch, and
    /// for its setting up when it is done.
    pub(super) fn next_look(&self, now: Instant) -> Option<Instant> {
        let watch = self.watch.next_look(now, |watch| watch.next_look(now));
        [self.due, watch].into_iter().flatten().min()
    }

    /// Take the watch once it is set up, and send for the marks again when
    /// it says the repository changed.
    pub(super) fn look(&mut self, now: Instant) {
        let _ = self.watch.adopt();
        let changed = self.watch.get_mut().and_then(|watch| watch.changed(now));
        if changed.is_some() && self.due.is_none() {
            self.due = Some(now);
        }
    }

    /// Shown, it is asked for what changed while out of sight, which watches
    /// it anew.
    pub(super) fn on_shown(&mut self) {
        if self.watch.show_starting(|| None) == Freshness::Stale {
            self.ask_soon();
        }
    }

    /// Take git's answer to one of the two refresh commands: the root, which
    /// sends for the status, or the status, which becomes the marks. A
    /// directory outside any repository has no marks. A status that fails in
    /// a repository (git part-way through a rebase or a checkout) keeps the
    /// marks and the watch, and is asked for again shortly.
    pub(super) fn on_reply(&mut self, tag: &str, succeeded: bool, stdout: &str) -> EditorOutcome {
        if !succeeded && tag == vcs::TAG_ROOT {
            self.marks = GitMarks::default();
            self.top = None;
            self.watch.stop();
            return EditorOutcome::Consumed;
        }
        if !succeeded {
            let wait = GIT_RETRY
                .saturating_mul(1 << self.failures.min(5))
                .min(GIT_RETRY_MOST);
            self.failures += 1;
            self.due.get_or_insert(Instant::now() + wait);
            return EditorOutcome::Consumed;
        }
        if tag == vcs::TAG_ROOT {
            let Some((top, git_dir)) = vcs::parse_root(stdout) else {
                return EditorOutcome::Consumed;
            };
            self.follow(&top, &git_dir);
            self.top = Some(top);
            return self.job(vcs::status_request(&self.dir));
        }
        self.failures = 0;
        if let Some(top) = &self.top {
            self.marks = vcs::marks(top, stdout);
        }
        EditorOutcome::Consumed
    }

    /// Set up the watch over the repository at `top`, whose own files are in
    /// `git_dir`, unless it is already followed or being set up.
    fn follow(&mut self, top: &Path, git_dir: &Path) {
        let followed = self.watch.get().is_some_and(|watch| watch.root() == top);
        if followed || self.watch.is_starting() {
            return;
        }
        self.watch
            .set_starting(TreeWatch::start_in_background(top, Some(git_dir)));
    }

    /// `request`, marked as this repository's.
    fn job(&self, mut request: CommandRequest) -> EditorOutcome {
        request.id = self.id;
        EditorOutcome::Job(JobRequest::Command(request))
    }
}

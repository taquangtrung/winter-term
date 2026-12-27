//! What each finished git command means for the view.

use std::path::PathBuf;

use crate::exec::{self, Pathspec, SequenceStep};
use winter_model::editor::{CommandOutput, EditorOutcome, JobRequest};

use super::commit::CommitContent;
use super::notice::{GitFailure, GitNotice};
use super::progress::Operation;
use super::requests::{Asked, DiffAsked, SpinOffAsked};
use super::{COMMIT_TITLE_HASH_LEN, GitEditor, NO_DIFFERENCES, REFS_TITLE, ReadDiff, now_unix};
use super::{diff, progress, rows, watch};
use crate::parse;

/// Tags of the changes that can stop part-way (a rebase, a merge, a pull),
/// whose failure can still have changed the repository.
const PART_WAY_TAGS: [&str; 2] = [exec::TAG_CHANGED, exec::TAG_PULL];

/// What git says when the message or the plan it opened in an editor came
/// back empty, and what it gave up then: the user aborted it there, which is
/// no failure. Git runs in one locale, so these are always its words.
const ABORTED_IN_EDITOR: [(&str, &str); 4] = [
    ("Aborting commit due to empty commit message.", "commit"),
    ("error: Empty commit message.", "merge commit"),
    ("error: nothing to do", "rebase"),
    ("fatal: no tag message?", "tag"),
];

/// What a failed rebase whose plan left a merge out says before git's own
/// words, which name only the conflict.
const MERGES_LEFT_OUT: &str = "The commits include a merge, which this rebase left out: it replays \
    the merged commits one at a time, so conflicts the merge settled come back. Abort (x), then \
    turn on -r (Keep merges in the plan) and rebase again, or to squash them all into one commit, \
    reset softly to where they start (O s) and commit.";

// ========================================================================
// GitEditor: replies
// ========================================================================

impl GitEditor {
    /// The report of the failed `output`, asked as `asked` says: the command
    /// that changed the repository named as it failed (`git rebase main
    /// failed`), what git said under it, and, where it left git stopped
    /// part-way (a rebase on a conflict), the button that gives that up. A
    /// rebase whose plan left a merge out says so first, since git does not.
    fn failure(&mut self, output: &CommandOutput, asked: Option<&Asked>) -> GitNotice {
        let change = exec::CHANGE_TAGS.contains(&output.tag);
        let abort = self
            .repo
            .git_dir
            .as_deref()
            .filter(|_| change)
            .and_then(progress::stopped_in)
            .and_then(Operation::abort)
            .map(|(_, label)| label);
        let hint = matches!(asked, Some(Asked::RebaseDroppingMerges)).then_some(MERGES_LEFT_OUT);
        GitNotice::Failed(GitFailure {
            abort,
            command: self.announced.take().filter(|_| change),
            detail: output.failure_detail(),
            hint,
        })
    }

    /// Give up whatever git is stopped part-way through, the failure dialog's
    /// action: looked up again, since git may have finished meanwhile.
    pub(super) fn abort_stopped(&mut self) -> EditorOutcome {
        let (Some(root), Some(git_dir)) = (self.repo.root.clone(), self.repo.git_dir.as_deref())
        else {
            return EditorOutcome::Consumed;
        };
        match progress::stopped_in(git_dir).and_then(Operation::abort) {
            Some((verb, _)) => {
                let abort = exec::sequence(&root, verb, SequenceStep::Abort, None);
                self.announce(EditorOutcome::Job(abort))
            }
            None => {
                self.notice = Some(GitNotice::NothingToAbort);
                EditorOutcome::Consumed
            }
        }
    }

    /// What a finished command means for the view.
    pub(super) fn on_command(&mut self, output: CommandOutput) -> EditorOutcome {
        // What this request was asked for, taken whatever the answer: a
        // request that failed is no longer waited on either.
        let asked = self.in_flight.answer(output.id);
        // The upstream read fails on a branch that tracks nothing, which is
        // its answer rather than a failure: the chain carries on past it.
        // So does the push menu's read of the config, which finds nothing to
        // print in a repository with no remotes and says so by failing.
        // And reading `HEAD`'s copy fails for a file the last commit does not
        // have, which the diff tool compares with nothing.
        let answered = matches!(
            output.tag,
            exec::TAG_UNPULLED | exec::TAG_PUSH_CONTEXT | exec::TAG_SHOW_HEAD
        );
        if !exec::succeeded(&output) && !answered {
            // Whichever read failed, nothing is coming to fill the view in, and
            // the placeholder would hide the failure it is waiting out.
            self.repo.loaded = true;
            self.watch.watching = None;
            self.notice = Some(match aborted_in_editor(&output) {
                Some(what) => {
                    self.announced = None;
                    GitNotice::Aborted(what)
                }
                None => self.failure(&output, asked.as_ref()),
            });
            // A change that can stop part-way can fail having changed the
            // repository: a rebase whose plan was cancelled has let go of its
            // state, and one stopped on a conflict has left it. The view
            // reads it again.
            if PART_WAY_TAGS.contains(&output.tag) {
                return self.refresh();
            }
            return EditorOutcome::Consumed;
        }
        match output.tag {
            exec::TAG_ROOT => {
                // Two lines: the working tree, then where the repository keeps
                // its own files, which a worktree or a submodule puts outside
                // the tree entirely.
                let mut lines = output.stdout.lines();
                let root = PathBuf::from(lines.next().unwrap_or_default().trim());
                self.repo.git_dir = lines
                    .next()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(PathBuf::from);
                self.repo.root = Some(root.clone());
                if !self.staged_only {
                    self.watch
                        .tree
                        .set_starting(watch::TreeWatch::start_in_background(
                            &root,
                            self.repo.git_dir.as_deref(),
                        ));
                }
                if self.staged_only {
                    return EditorOutcome::Job(exec::diff_all(&root, true, None));
                }
                EditorOutcome::Job(exec::status(&root))
            }
            exec::TAG_STATUS => {
                let watched = self.watch.watching.take();
                // A read made only to notice a change to the files redraws
                // nothing when it finds none. An open diff is read from the
                // files themselves, which the status does not show changing,
                // so it is always read again; and a change inside git's
                // directory (a commit, a fetch, a stash) reads everything
                // whatever the status says, since none of it shows there.
                let unchanged = self.repo.last_status.as_deref() == Some(output.stdout.as_str());
                self.repo.last_status = Some(output.stdout.clone());
                let files_only = watched == Some(watch::Read::Status);
                // Every diff read before now is out of date. It stays shown
                // until it is read again, so the rows do not come and go
                // under the reader, but no patch is built from it: it could
                // apply to the wrong lines.
                self.repo.status_reads += 1;
                if files_only && unchanged {
                    return self.request_stale_diff();
                }
                self.repo.status = parse::parse_status(&output.stdout);
                self.repo.loaded = true;
                self.forget_unlisted_files();
                self.rebuild();
                // Files changing changes nothing past the status but the open
                // diffs: the commits, the stashes, and the refs are as they were.
                if files_only {
                    return self.request_stale_diff();
                }
                match &self.repo.root {
                    Some(root) => EditorOutcome::Job(exec::recent_log(root, self.recent_count)),
                    None => EditorOutcome::Consumed,
                }
            }
            exec::TAG_RESOLVE => match (&self.repo.root, asked) {
                (Some(root), Some(Asked::Resolve(path))) => {
                    self.notice = Some(GitNotice::Resolved(path.clone()));
                    EditorOutcome::Job(exec::stage(root, &[Pathspec::new(path)]))
                }
                _ => EditorOutcome::Consumed,
            },
            exec::TAG_DIFF | exec::TAG_DIFF_UNTRACKED => {
                // An answer asked for before the status last changed is
                // dropped; the file is still open, so it is asked for again.
                if let Some(Asked::Diff(DiffAsked { file, under })) = asked
                    && under == self.repo.status_reads
                {
                    let diff = diff::parse_diff(&output.stdout);
                    let shown = self.repo.diffs.get(&file);
                    let changed = shown.is_none_or(|read| read.diff != diff);
                    self.repo.diffs.insert(file, ReadDiff { diff, under });
                    if changed {
                        self.rebuild();
                    }
                }
                self.request_stale_diff()
            }
            // The status refresh is a chain: each read asks for the next, so
            // the view fills in from one pass rather than firing five jobs at
            // once and racing them.
            exec::TAG_LOG => {
                let mut commits = parse::parse_decorated_log(&output.stdout);
                self.repo.more_commits = commits.len() > self.recent_count;
                commits.truncate(self.recent_count);
                self.repo.commits = commits;
                self.rebuild();
                match &self.repo.root {
                    Some(root) => EditorOutcome::Job(exec::stash_entries(root)),
                    None => EditorOutcome::Consumed,
                }
            }
            exec::TAG_PUSH_CONTEXT => self.open_push_menu(&output.stdout),
            exec::TAG_PUSH_REMOTE_SET => match self.repo.root.clone() {
                Some(root) => self.push_after_setting_remote(&root),
                None => EditorOutcome::Consumed,
            },
            exec::TAG_CANDIDATES => {
                let Some(question) = self.menus.pending_pick.take() else {
                    return EditorOutcome::Consumed;
                };
                let listed = self
                    .push_destinations(question.tag, &output.stdout)
                    .unwrap_or_else(|| output.stdout.clone());
                // A remote's own `HEAD` is a pointer at one of the names
                // already listed, never an answer of its own.
                match question.over_lines(&listed, |name| !name.ends_with("/HEAD")) {
                    Some(request) => EditorOutcome::Pick(request),
                    // With nothing to choose from there is still a question
                    // to answer, so it falls back to being typed.
                    None => self.ask(question.tag, &format!("{}: ", question.label)),
                }
            }
            exec::TAG_STASHES => {
                self.repo.stashes = parse::parse_stash_list(&output.stdout);
                self.rebuild();
                match &self.repo.root {
                    Some(root) => EditorOutcome::Job(exec::remotes(root)),
                    None => EditorOutcome::Consumed,
                }
            }
            exec::TAG_REMOTES => {
                self.repo.remotes = output
                    .stdout
                    .lines()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string)
                    .collect();
                match &self.repo.root {
                    Some(root) => EditorOutcome::Job(exec::unpulled(root)),
                    None => EditorOutcome::Consumed,
                }
            }
            exec::TAG_UNPULLED => {
                // A branch tracking nothing makes this fail, which is not a
                // failure worth reporting: it is behind nothing.
                self.repo.unpulled = match exec::succeeded(&output) {
                    true => parse::parse_decorated_log(&output.stdout),
                    false => Vec::new(),
                };
                self.rebuild();
                match &self.repo.git_dir {
                    Some(dir) => {
                        EditorOutcome::Job(JobRequest::ReadFiles(progress::state_files(dir)))
                    }
                    None => self.request_stale_diff(),
                }
            }
            // A blame and a plain read differ only in what the view is called.
            exec::TAG_BLAME | exec::TAG_READ => {
                if output.stdout.trim().is_empty() {
                    self.notice = Some(GitNotice::NothingToShow);
                } else {
                    let title = if output.tag == exec::TAG_BLAME {
                        "Blame"
                    } else {
                        "Output"
                    };
                    let blamed = match asked {
                        Some(Asked::Blame(path)) => Some(path),
                        _ => None,
                    };
                    self.show_output(title, &output.stdout, false);
                    if let Some(output) = self.output.as_mut() {
                        output.blamed = blamed;
                    }
                }
                EditorOutcome::Consumed
            }
            // A whole diff fills the view decorated, line for line.
            // A comparison fills the view as a commit does, opened all the
            // way, since it is the whole point of the view; two files that
            // are the same say so in place of a diff.
            exec::TAG_SHOW_HEAD => match asked {
                Some(Asked::Head(path)) => self.head_read(&output, path),
                _ => EditorOutcome::Consumed,
            },
            // The branches and tags fill their view a row a ref, each one
            // to act on.
            exec::TAG_REFS => {
                let rows = rows::ref_rows(&output.stdout);
                match rows.is_empty() {
                    true => self.notice = Some(GitNotice::NothingToShow),
                    false => self.show_painted(REFS_TITLE, rows),
                }
                EditorOutcome::Consumed
            }
            exec::TAG_COMPARE => {
                self.repo.loaded = true;
                let title = self
                    .comparison
                    .as_ref()
                    .map(|comparison| comparison.title().to_string())
                    .unwrap_or_default();
                if output.code == Some(0) {
                    self.show_output(&title, NO_DIFFERENCES, false);
                    return EditorOutcome::Consumed;
                }
                let lines: Vec<String> = output.stdout.lines().map(str::to_string).collect();
                self.show_commit(&title, CommitContent::parse(&lines));
                self.open_whole_commit();
                EditorOutcome::Consumed
            }
            exec::TAG_DIFF_VIEW => {
                if output.stdout.trim().is_empty() {
                    self.notice = Some(GitNotice::NothingToShow);
                } else {
                    let lines: Vec<String> = output.stdout.lines().map(str::to_string).collect();
                    self.show_painted("Diff", rows::diff_view_rows(&lines));
                }
                EditorOutcome::Consumed
            }
            // The log view lists commits the way the status tail does, rather
            // than as the raw lines git wrote, so both read the same.
            exec::TAG_LOG_VIEW => {
                let mut commits = parse::parse_decorated_log(&output.stdout);
                if commits.is_empty() {
                    self.notice = Some(GitNotice::NothingToShow);
                } else {
                    // The commit past the page only says whether there are
                    // more: shown, it would be one the next page repeats.
                    let more = commits.len() > self.log_count;
                    commits.truncate(self.log_count);
                    let painted = rows::log_rows(
                        &commits,
                        self.repo.root.as_deref(),
                        now_unix(),
                        more,
                        (self.cols > 0).then_some(self.cols),
                    );
                    self.show_painted("Log", painted);
                    // The load-more key only means anything while a log shows.
                    if let Some(output) = &mut self.output {
                        output.more = more;
                        output.log_commits = Some(commits);
                    }
                }
                EditorOutcome::Consumed
            }
            // A commit fills the view as its content: the summary it was shown
            // with, then its files banded and their hunks decorated, the way
            // the working tree reads.
            exec::TAG_SHOW => {
                if output.stdout.trim().is_empty() {
                    self.notice = Some(GitNotice::NothingToShow);
                } else {
                    let lines: Vec<String> = output.stdout.lines().map(str::to_string).collect();
                    let title = commit_title(&output.stdout);
                    self.show_commit(&title, CommitContent::parse(&lines));
                }
                EditorOutcome::Consumed
            }
            exec::TAG_REBASE_FROM => match self.repo.root.clone() {
                Some(root) => self.interactive_rebase(&root, exec::rebase_start(&output.stdout)),
                None => EditorOutcome::Consumed,
            },
            exec::TAG_REBASE_MERGES => match (self.repo.root.clone(), asked) {
                (Some(root), Some(Asked::RebaseMerges(start))) => {
                    let drops_merges = !output.stdout.trim().is_empty();
                    self.start_interactive_rebase(&root, &start, drops_merges)
                }
                _ => EditorOutcome::Consumed,
            },
            exec::TAG_REWORD_FROM => {
                let Some(root) = self.repo.root.clone() else {
                    return EditorOutcome::Consumed;
                };
                let editor = self.git_editor.clone();
                match exec::reword_commit(&root, &output.stdout, editor) {
                    Some(job) => EditorOutcome::Job(job),
                    None => {
                        self.notice = Some(GitNotice::NoCommitToReword);
                        EditorOutcome::Consumed
                    }
                }
            }
            // The new branch is checked out: put the one left behind back
            // where its upstream is.
            exec::TAG_SPIN_OFF => match (self.repo.root.clone(), asked) {
                (Some(root), Some(Asked::SpinOff(SpinOffAsked { from, upstream }))) => {
                    EditorOutcome::Job(exec::branch_reset(&root, &from, &upstream))
                }
                _ => self.reread(),
            },
            // The fixup is made: find where the commit it fixes starts from,
            // then fold it in from there.
            exec::TAG_INSTANT_FIXUP => match (self.repo.root.clone(), asked) {
                (Some(root), Some(Asked::Squash(rev))) => {
                    EditorOutcome::Job(exec::squash_from(&root, &rev))
                }
                _ => self.reread(),
            },
            exec::TAG_SQUASH_FROM => match self.repo.root.clone() {
                Some(root) => EditorOutcome::Job(exec::autosquash(&root, &output.stdout)),
                None => self.reread(),
            },
            exec::TAG_REMOTE_URL => {
                let url = browser_url(output.stdout.trim());
                match url {
                    Some(url) => EditorOutcome::OpenExternal(std::path::PathBuf::from(url)),
                    None => {
                        self.notice = Some(GitNotice::NoWebUrl);
                        EditorOutcome::Consumed
                    }
                }
            }
            // Anything that changed the repository: report it and re-read
            // what is showing, the output if one is up.
            tag => {
                self.notice = report_for(tag, &output);
                self.reread()
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Name the view showing one commit, from the `git show` output itself.
///
/// The abbreviated hash and the subject, which is what identifies a commit to a
/// reader. Taken from the output rather than from the row the cursor was on, so
/// the title cannot disagree with what is underneath it.
fn commit_title(shown: &str) -> String {
    let mut hash = String::new();
    let mut subject = String::new();
    for line in shown.lines() {
        match line.strip_prefix("commit ") {
            Some(rest) if hash.is_empty() => {
                hash = rest.split_whitespace().next().unwrap_or(rest).to_string();
                hash.truncate(COMMIT_TITLE_HASH_LEN);
            }
            // The subject is the first indented line of the message block, which
            // is the first thing after the headers that is neither blank nor a
            // header of its own.
            _ => {
                if !hash.is_empty()
                    && subject.is_empty()
                    && let Some(text) = line.strip_prefix("    ")
                {
                    subject = text.trim().to_string();
                }
            }
        }
    }
    match (hash.is_empty(), subject.is_empty()) {
        (true, _) => "Commit".to_string(),
        (false, true) => format!("Commit {hash}"),
        (false, false) => format!("Commit {hash}{}{subject}", super::SUBJECT_GAP),
    }
}

/// Turn a git remote URL into one a browser can open: an `ssh` remote becomes
/// its `https` form, and anything else is left alone if it already is one.
pub(super) fn browser_url(remote: &str) -> Option<String> {
    if remote.starts_with("http://") || remote.starts_with("https://") {
        return Some(remote.trim_end_matches(".git").to_string());
    }
    // `git@host:owner/repo.git`, the form every forge hands out.
    let rest = remote.strip_prefix("git@")?;
    let (host, path) = rest.split_once(':')?;
    Some(format!("https://{host}/{}", path.trim_end_matches(".git")))
}

/// What to say in the header after a command that changed something, or
/// `None` where the re-read view already says it: staging and unstaging move
/// the file between the section headings, and discarding drops it from the
/// list.
fn report_for(tag: &'static str, output: &CommandOutput) -> Option<GitNotice> {
    let detail = output
        .stdout
        .lines()
        .chain(output.stderr.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    match tag {
        exec::TAG_FETCH => Some(GitNotice::Fetched),
        exec::TAG_PULL => Some(GitNotice::Pulled(detail.to_string())),
        exec::TAG_PUSH => Some(GitNotice::Pushed),
        exec::TAG_DISCARD | exec::TAG_STAGE | exec::TAG_UNSTAGE => None,
        _ => Some(GitNotice::Changed(detail.to_string())),
    }
}

/// What the user aborted in the editor git opened, where the change
/// `output` answers stopped there: `commit`, `rebase`.
fn aborted_in_editor(output: &CommandOutput) -> Option<&'static str> {
    if !exec::CHANGE_TAGS.contains(&output.tag) {
        return None;
    }
    let said = |words: &str| output.stderr.lines().any(|line| line.trim() == words);
    ABORTED_IN_EDITOR
        .iter()
        .find(|(words, _)| said(words))
        .map(|(_, what)| *what)
}

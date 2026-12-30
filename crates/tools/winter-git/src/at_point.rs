//! What a key does to the thing under the cursor: open it, apply or reset to
//! it, yank it, blame it, compare it, or ignore it.

use std::path::Path;

use crate::exec::{self, Pathspec, ResetMode, Rev};
use winter_base::bytes_text;
use winter_model::background::Background;
use winter_model::editor::{CommandOutput, DiffRequest, DiffText, EditorOutcome, SpawnRequest};
use winter_model::paint::row_text;
use winter_model::text_file;

use super::notice::GitNotice;
use super::popup::{Popup, PopupState, REBASE_MERGES};
use super::requests::Asked;
use super::rows::{FileRow, HunkRow, Item};
use super::{
    ASK_REBASE, ASK_RESET_MIXED, DEFAULT_REMOTE, GitEditor, HeadCompare, IGNORE_THREAD,
    IGNORE_WAIT, WORKTREE_READ_THREAD, append_line, ignore_pattern,
};

// ========================================================================
// GitEditor: acting on what is at point
// ========================================================================

impl GitEditor {
    /// Push a popup state onto the menu stack.
    pub(super) fn push_popup(&mut self, state: PopupState) -> EditorOutcome {
        self.menus.selected = 0;
        self.menus.stack.push(state);
        self.menus.sync();
        EditorOutcome::Consumed
    }

    /// Pop the current popup state from the menu stack.
    /// If the stack becomes empty, the action menu is dismissed.
    pub(super) fn pop_popup(&mut self) -> EditorOutcome {
        self.menus.stack.pop();
        self.menus.selected = 0;
        self.menus.sync();
        EditorOutcome::Consumed
    }

    /// Dismiss all popups and clear the stack.
    pub(super) fn dismiss_popup(&mut self) -> EditorOutcome {
        self.menus.stack.clear();
        self.menus.selected = 0;
        self.menus.sync();
        EditorOutcome::Consumed
    }

    /// Open a menu, which owns the next keystroke.
    pub(super) fn open_popup(&mut self, popup: Popup) -> EditorOutcome {
        if self.menus.popup != Some(popup) {
            self.menus.selected = 0;
        }
        // A submenu of the one shown stacks on it, as the first menu does.
        let opens_on_current =
            popup.parent().is_some() && popup.parent() == self.menus.current_popup();
        if opens_on_current || self.menus.stack.is_empty() {
            self.menus.stack.push(PopupState::Menu(popup));
        } else if self.menus.current_popup() != Some(popup) {
            self.menus.stack = vec![PopupState::Menu(popup)];
        }
        self.menus.sync();
        EditorOutcome::Consumed
    }

    /// The keymap's `a` and `-`: apply or reverse the hunk under the cursor,
    /// doing nothing when the cursor is not on one.
    pub(super) fn apply_at_point(&mut self, target: exec::ApplyTarget) -> EditorOutcome {
        self.apply_revision_at_point(target)
            .or_else(|| self.apply_hunk(target))
            .unwrap_or(EditorOutcome::Consumed)
    }

    /// `a` or `-` over a stash or a commit, as magit has them: a stash
    /// applied with what it had staged, a commit's changes brought in or
    /// taken back out, left uncommitted. `None` off those rows.
    pub(super) fn apply_revision_at_point(
        &self,
        target: exec::ApplyTarget,
    ) -> Option<EditorOutcome> {
        let root = self.repo.root.as_ref()?;
        let reverse = target == exec::ApplyTarget::IndexReverse;
        let request = match self.selected()?.item.clone() {
            Item::Stash(index) if !reverse => {
                exec::stash_apply(root, &Rev::parse(&self.repo.stashes.get(index)?.name).ok()?)
            }
            Item::Commit(hash) => {
                let rev = Rev::parse(&hash).ok()?;
                match reverse {
                    true => exec::revert_changes(root, &rev),
                    false => exec::cherry_pick_changes(root, &rev),
                }
            }
            _ => return None,
        };
        Some(EditorOutcome::Job(request))
    }

    /// Reset to the commit under the cursor, which is the only revision the
    /// view can name without asking.
    pub(super) fn reset_at_point(&mut self, mode: ResetMode) -> EditorOutcome {
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        match self.revision_at_cursor().map(|rev| Rev::parse(&rev)) {
            Some(Ok(rev)) => EditorOutcome::Job(exec::reset(&root, mode, &rev)),
            Some(Err(_)) | None => self.ask(ASK_RESET_MIXED, "Reset (mixed) to: "),
        }
    }

    /// Rebase interactively from the commit the cursor is on, keeping it and
    /// every commit after it in the plan, as magit's `r i` does. Off a commit
    /// there is nothing to start from, so the plan is of what the branch has
    /// over one picked from a list instead.
    ///
    /// Picking the checked-out branch itself, the only way in before, gives
    /// git an empty plan: rewriting the last few commits needs a start below
    /// them, which only a commit can say.
    pub(super) fn rebase_interactively(&mut self, root: &Path) -> EditorOutcome {
        match self.revision_at_cursor().map(|rev| Rev::parse(&rev)) {
            Some(Ok(commit)) => EditorOutcome::Job(exec::rebase_from(root, &commit)),
            Some(Err(_)) | None => self.pick(ASK_REBASE, "Rebase onto", exec::Candidates::Branches),
        }
    }

    /// Copy what the cursor is on: a commit hash, or a path.
    /// Copy the row under the cursor as it reads.
    pub(super) fn yank_line(&self) -> EditorOutcome {
        match self.selected().map(|row| row_text(&row.spans)) {
            Some(text) if !text.trim().is_empty() => EditorOutcome::Yank(text.trim().to_string()),
            Some(_) | None => EditorOutcome::Consumed,
        }
    }

    pub(super) fn yank_at_point(&mut self) -> EditorOutcome {
        let value = self.revision_at_cursor().or_else(|| self.path_at_cursor());
        match value {
            Some(value) => EditorOutcome::Yank(value),
            None => EditorOutcome::Consumed,
        }
    }

    /// Blame the file the cursor is on, or on one of its hunks: a heading or a
    /// commit has no single path to run against.
    pub(super) fn blame_at_point(&mut self) -> EditorOutcome {
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        match self.selected().map(|row| row.item.clone()) {
            Some(Item::File(FileRow { path, .. })) | Some(Item::Hunk(HunkRow { path, .. })) => {
                let job = exec::blame(&root, &Pathspec::new(path.clone()));
                EditorOutcome::Job(self.in_flight.ask(job, Asked::Blame(path)))
            }
            _ => {
                self.notice = Some(GitNotice::NoFileToBlame);
                EditorOutcome::Consumed
            }
        }
    }

    /// The file at point as `HEAD` has it against the working tree, in the
    /// diff tool: `HEAD`'s copy is read first.
    pub(super) fn diff_tool_at_point(&mut self) -> EditorOutcome {
        let (Some(root), Some(path)) = (self.repo.root.clone(), self.path_at_cursor()) else {
            self.notice = Some(GitNotice::NoFileToCompare);
            return EditorOutcome::Consumed;
        };
        let job = exec::show_head(&root, &path);
        EditorOutcome::Job(self.in_flight.ask(job, Asked::Head(path)))
    }

    /// `HEAD`'s copy of the file the diff tool was asked for: compare it
    /// with the working tree's.
    pub(super) fn head_read(&mut self, output: &CommandOutput, path: String) -> EditorOutcome {
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        let head: Vec<String> = match output.succeeded() {
            true => output.stdout.lines().map(str::to_string).collect(),
            // A file the last commit does not have is compared with nothing.
            false => Vec::new(),
        };
        // The working tree's copy is read off the window's thread: a large
        // file or a slow mount would otherwise hold the window.
        let file = root.join(bytes_text::to_path(&path));
        let from = file.clone();
        let read = Background::start(WORKTREE_READ_THREAD, move |_| text_file::load(&from).ok());
        self.head_compare = Some(HeadCompare {
            file,
            head,
            path,
            read,
        });
        EditorOutcome::Consumed
    }

    /// The diff tool's comparison of `HEAD`'s copy with the working tree's,
    /// once the working tree's has been read: `None` while it is still
    /// being read, or when nothing is. A file the working tree has no text
    /// of (gone, or not text) is compared as empty and is no file to write
    /// back to, so a save from the diff cannot wipe it.
    pub(super) fn take_head_compare(&mut self) -> Option<EditorOutcome> {
        let done = self
            .head_compare
            .take_if(|compare| compare.read.is_done())?;
        let loaded = done.read.poll().flatten();
        let (lines, shape, stamp) = match loaded {
            Some(loaded) => (loaded.lines, Some(loaded.shape), Some(loaded.stamp)),
            None => (Vec::new(), None, None),
        };
        Some(EditorOutcome::Diff(DiffRequest {
            ancestor: None,
            merge: None,
            texts: vec![
                DiffText {
                    label: format!("HEAD:{}", done.path),
                    lines: done.head,
                    path: None,
                    shape: None,
                    stamp: None,
                },
                DiffText {
                    label: done.path,
                    lines,
                    path: shape.is_some().then_some(done.file),
                    shape,
                    stamp,
                },
            ],
        }))
    }

    /// Ask for the remote's URL, which the reply turns into a browser editor.
    pub(super) fn open_in_remote(&self) -> EditorOutcome {
        match &self.repo.root {
            Some(root) => EditorOutcome::Job(exec::remote_url(root, DEFAULT_REMOTE)),
            None => EditorOutcome::Consumed,
        }
    }

    /// Rebase interactively from `start` (a commit, or the root). Without
    /// `-r`, git leaves merges out of the plan and replays what they merged
    /// one commit at a time, so the range is first asked for a merge, which a
    /// failure then names (see [`Self::start_interactive_rebase`]).
    pub(super) fn interactive_rebase(&mut self, root: &Path, start: &str) -> EditorOutcome {
        let keeps_merges = self.menus.flags_for(Popup::Rebase).contains(&REBASE_MERGES);
        if self.git_editor.is_none() || keeps_merges {
            return self.start_interactive_rebase(root, start, false);
        }
        match exec::rebase_merges(root, start) {
            Some(job) => {
                let asked = Asked::RebaseMerges(start.to_string());
                EditorOutcome::Job(self.in_flight.ask(job, asked))
            }
            None => self.start_interactive_rebase(root, start, false),
        }
    }

    /// Start the interactive rebase from `start`: a job whose plan opens in a
    /// tab of this window, so a rebase that cannot start is reported rather
    /// than left in a terminal. `drops_merges` when its plan leaves a merge
    /// out, which its failure then names. Without Winter as git's editor,
    /// git's own needs a terminal, so it runs in a pane of its own.
    pub(super) fn start_interactive_rebase(
        &mut self,
        root: &Path,
        start: &str,
        drops_merges: bool,
    ) -> EditorOutcome {
        let flags = self.menus.flags_for(Popup::Rebase);
        let args = exec::interactive_rebase_of(start, &flags);
        let Some(editor) = self.git_editor.clone() else {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            return self.spawn_git(root, &args);
        };
        let job = exec::interactive_rebase(root, args, editor);
        match drops_merges {
            true => EditorOutcome::Job(self.in_flight.ask(job, Asked::RebaseDroppingMerges)),
            false => EditorOutcome::Job(job),
        }
    }

    /// Run git in a pane of its own, for a command that wants a terminal.
    pub(super) fn spawn_git(&self, root: &std::path::Path, args: &[&str]) -> EditorOutcome {
        EditorOutcome::Spawn(SpawnRequest {
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: root.to_path_buf(),
            program: "git".to_string(),
        })
    }

    /// The path the cursor is on, whatever kind of row it is.
    pub(super) fn path_at_cursor(&self) -> Option<String> {
        match self.selected().map(|row| &row.item) {
            Some(Item::File(file)) => Some(file.path.clone()),
            Some(Item::Hunk(hunk)) => Some(hunk.path.clone()),
            _ => None,
        }
    }

    /// The revision the cursor is on, for a command that takes one: in the
    /// output while one fills the view (a log's commits), else the status.
    pub(super) fn revision_at_cursor(&self) -> Option<String> {
        let row = match &self.output {
            Some(output) => output.rows.get(output.list.cursor()),
            None => self.selected(),
        };
        match row.map(|row| &row.item) {
            Some(Item::Commit(hash)) => Some(hash.clone()),
            _ => None,
        }
    }

    /// Append the path under the cursor to `.gitignore`, by extension when
    /// asked. Writing the file directly is simpler than any git command for it.
    pub(super) fn ignore_path(&mut self, by_extension: bool) -> EditorOutcome {
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        let Some(path) = self.path_at_cursor() else {
            return EditorOutcome::Consumed;
        };
        let pattern = ignore_pattern(&path, by_extension);
        let file = root.join(".gitignore");
        // Written off the window's thread: the file may sit on a slow mount
        // like any other in the tree.
        let work = Background::start(IGNORE_THREAD, move |_| {
            append_line(&file, &pattern)
                .map(|()| pattern)
                .map_err(|e| e.to_string())
        });
        match work.wait(IGNORE_WAIT) {
            Some(written) => self.take_ignored(written),
            None => {
                self.ignoring = Some(work);
                EditorOutcome::Consumed
            }
        }
    }

    /// Report what appending to `.gitignore` came to, and read the tree
    /// again so the ignored file leaves the view.
    pub(super) fn take_ignored(&mut self, written: Result<String, String>) -> EditorOutcome {
        match written {
            Ok(pattern) => {
                self.notice = Some(GitNotice::Ignored(pattern));
                self.refresh()
            }
            Err(e) => {
                self.notice = Some(GitNotice::Invalid(e));
                EditorOutcome::Consumed
            }
        }
    }
}

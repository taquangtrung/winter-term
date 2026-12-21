//! The questions the view asks, and what each answer runs.

use std::path::Path;

use crate::exec::{self, LogScope, ResetMode, Rev};
use winter_model::editor::{EditorOutcome, PickQuestion, PromptMode, PromptReply, PromptRequest};

use super::notice::GitNotice;
use super::popup::{Popup, PopupState};
use super::rows::RefRow;
use super::{
    ASK_BRANCH_CHECKOUT, ASK_BRANCH_CREATE, ASK_BRANCH_CREATE_HERE, ASK_BRANCH_DELETE,
    ASK_BRANCH_DELETE_FORCE, ASK_BRANCH_DELETE_REMOTE, ASK_BRANCH_RENAME, ASK_CHERRY_PICK,
    ASK_CUSTOM, ASK_DIFF_BRANCH, ASK_DIFF_RANGE, ASK_DIFF_REV, ASK_FETCH_REMOTE, ASK_FIXUP,
    ASK_INSTANT_FIXUP, ASK_LOG_OTHER, ASK_LOG_PICKAXE, ASK_LOG_REGEX, ASK_MERGE, ASK_MERGE_EDIT,
    ASK_MERGE_NO_COMMIT, ASK_MERGE_SQUASH, ASK_PULL_FROM, ASK_REBASE, ASK_REMOTE_ADD,
    ASK_REMOTE_PRUNE, ASK_REMOTE_REMOVE, ASK_RESET_HARD, ASK_RESET_INDEX, ASK_RESET_MIXED,
    ASK_RESET_SOFT, ASK_RESET_WORKTREE, ASK_REVERT, ASK_SEARCH, ASK_SHOW_COMMIT, ASK_SPIN_OFF,
    ASK_STASH, ASK_SUBMODULE_ADD, ASK_SUBMODULE_DEINIT, ASK_TAG_CREATE, ASK_TAG_DELETE,
    ASK_WORKTREE_ADD, ASK_WORKTREE_REMOVE, Discard, GitEditor,
};
use crate::parse::RefKind;

// ========================================================================
// GitEditor: questions
// ========================================================================

impl GitEditor {
    /// Ask the same question [`ask`](Self::ask) does, but over the names it
    /// can be answered with: the reader filters a list instead of spelling a
    /// branch out. The names are read first, so this hands back the job that
    /// reads them and the answer comes through the same tag either way.
    pub(super) fn pick(
        &mut self,
        tag: &'static str,
        label: &str,
        kind: exec::Candidates,
    ) -> EditorOutcome {
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        let question = PickQuestion::new(tag, label).with_placeholder(placeholder_for(kind));
        self.menus.pending_pick = Some(question);
        EditorOutcome::Job(exec::candidates(&root, kind))
    }

    /// Ask a one-line question, tagged so the answer finds its way back.
    pub(super) fn ask(&self, tag: &'static str, label: &str) -> EditorOutcome {
        self.ask_from(tag, label, String::new())
    }

    /// Ask a one-line question for a revision, starting from the commit
    /// under the cursor where there is one, so Enter takes it.
    pub(super) fn ask_revision(&self, tag: &'static str, label: &str) -> EditorOutcome {
        self.ask_from(tag, label, self.revision_at_cursor().unwrap_or_default())
    }

    /// Ask a one-line question starting from `initial`.
    fn ask_from(&self, tag: &'static str, label: &str, initial: String) -> EditorOutcome {
        EditorOutcome::Prompt(PromptRequest {
            initial,
            label: label.to_string(),
            mode: PromptMode::Text,
            tag,
        })
    }

    /// Ask what to move to, highlighting what it matches as it is typed.
    pub(super) fn ask_search(&self) -> EditorOutcome {
        EditorOutcome::Prompt(PromptRequest::search(ASK_SEARCH))
    }

    /// Discard what waits on the confirmation once the user says yes; what
    /// goes was decided when it was asked.
    pub(super) fn answer_confirmation(&mut self, yes: bool) -> EditorOutcome {
        self.release_wheel();
        let asked_from = std::mem::take(&mut self.menus.asked_from);
        match yes {
            true => self.discard(),
            false => {
                // A discard turned down is gone with the question that asked.
                self.menus.pending_discard = None;
                self.turned_down(asked_from)
            }
        }
    }

    /// A question turned down: one a menu's choice asked, from `asked_from`,
    /// goes back to the menu, as `Esc` in a submenu goes back to its parent.
    fn turned_down(&mut self, asked_from: Vec<PopupState>) -> EditorOutcome {
        if !asked_from.is_empty() {
            self.menus.stack = asked_from;
            self.menus.selected = 0;
            self.menus.sync();
            return EditorOutcome::Consumed;
        }
        self.notice = Some(GitNotice::Cancelled);
        EditorOutcome::Consumed
    }

    /// Run what an answered question asks for.
    pub(super) fn answer_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        self.release_wheel();
        let asked_from = std::mem::take(&mut self.menus.asked_from);
        let Some(answer) = reply.answer else {
            return self.turned_down(asked_from);
        };
        // A search is the one question that asks nothing of git, so it is
        // answered before the repository is required.
        if reply.tag == ASK_SEARCH {
            return self.search_for(&answer);
        }
        let Some(root) = self.repo.root.clone() else {
            return EditorOutcome::Consumed;
        };
        let answer = answer.trim().to_string();
        // The one question an empty answer means something for.
        if reply.tag == ASK_STASH {
            return EditorOutcome::Job(exec::stash_push(&root, &answer));
        }
        if answer.is_empty() {
            return EditorOutcome::Consumed;
        }
        if let Some(outcome) = self.answer_push(&root, reply.tag, &answer) {
            return outcome;
        }
        match reply.tag {
            ASK_CUSTOM => {
                let editor = self.git_editor.clone();
                match exec::custom(&root, &answer, editor) {
                    Ok(job) => EditorOutcome::Job(job),
                    Err(why) => {
                        self.notice = Some(GitNotice::Invalid(why.to_string()));
                        EditorOutcome::Consumed
                    }
                }
            }
            ASK_REMOTE_ADD => match answer.split_once(char::is_whitespace) {
                Some((name, url)) => {
                    EditorOutcome::Job(exec::remote_add(&root, name.trim(), url.trim()))
                }
                None => {
                    self.notice = Some(GitNotice::ExpectedNameAndUrl);
                    EditorOutcome::Consumed
                }
            },
            ASK_FETCH_REMOTE => EditorOutcome::Job(exec::fetch_remote(&root, &answer)),
            // A pattern is the flag's own value, joined to it, so one that
            // starts with `-` is never read as an option of its own.
            ASK_LOG_REGEX => self.log_of(&root, LogScope::Branch, &[format!("-G{answer}")]),
            ASK_LOG_PICKAXE => self.log_of(&root, LogScope::Branch, &[format!("-S{answer}")]),
            // A remote branch is named as its remote and its branch, which a
            // pull takes apart: `origin/feature` is `origin` and `feature`.
            ASK_PULL_FROM => match self.repo.split_remote(&answer) {
                Some((remote, branch)) => {
                    EditorOutcome::Job(exec::pull_from(&root, remote, branch))
                }
                None => {
                    self.notice = Some(GitNotice::ExpectedRemoteBranch);
                    EditorOutcome::Consumed
                }
            },
            ASK_BRANCH_DELETE_REMOTE => self.ask_delete_remote_branch(answer),
            ASK_REMOTE_PRUNE => EditorOutcome::Job(exec::remote_prune(&root, &answer)),
            ASK_REMOTE_REMOVE => EditorOutcome::Job(exec::remote_remove(&root, &answer)),
            ASK_SUBMODULE_ADD => {
                let mut words = answer.split_whitespace();
                match words.next() {
                    Some(url) => EditorOutcome::Job(exec::submodule_add(&root, url, words.next())),
                    None => EditorOutcome::Consumed,
                }
            }
            ASK_SUBMODULE_DEINIT => EditorOutcome::Job(exec::submodule_deinit(&root, &answer)),
            ASK_WORKTREE_ADD => EditorOutcome::Job(exec::worktree_add(&root, &answer)),
            ASK_WORKTREE_REMOVE => EditorOutcome::Job(exec::worktree_remove(&root, &answer)),
            // Everything else is answered with a revision or a ref's name,
            // which is refused when it could be read as an option instead.
            tag => match Rev::parse(&answer) {
                Ok(rev) => self.run_with_rev(&root, tag, &rev),
                Err(reason) => {
                    self.notice = Some(GitNotice::Invalid(reason.to_string()));
                    EditorOutcome::Consumed
                }
            },
        }
    }

    /// Ask before deleting `name`, a branch on a remote (`origin/old`): the
    /// question says it goes from the remote, for everyone, and a yes pushes
    /// its deletion there. A name naming no remote's branch is refused.
    fn ask_delete_remote_branch(&mut self, name: String) -> EditorOutcome {
        if self.repo.split_remote(&name).is_none() {
            self.notice = Some(GitNotice::Invalid(format!("{name} is no remote branch")));
            return EditorOutcome::Consumed;
        }
        self.menus.pending_discard = Some(Discard::Ref(RefRow {
            kind: RefKind::Remote,
            name,
        }));
        self.ask_discard_pending()
    }

    /// Run the command a question answered with a revision asks for.
    fn run_with_rev(&mut self, root: &Path, tag: &'static str, rev: &Rev) -> EditorOutcome {
        let job = match tag {
            ASK_BRANCH_CHECKOUT => exec::checkout(root, rev),
            ASK_BRANCH_CREATE => exec::branch_create(root, rev, true),
            ASK_BRANCH_CREATE_HERE => exec::branch_create(root, rev, false),
            ASK_BRANCH_DELETE => exec::branch_delete(root, rev, false),
            ASK_BRANCH_DELETE_FORCE => exec::branch_delete(root, rev, true),
            ASK_CHERRY_PICK => exec::cherry_pick(root, rev),
            ASK_DIFF_REV => exec::diff_all(root, false, Some(rev)),
            ASK_MERGE => exec::merge(root, rev, &self.menus.flags_for(Popup::Merge)),
            ASK_MERGE_EDIT => exec::merge_with(
                root,
                rev,
                "--edit",
                &self.menus.flags_for(Popup::Merge),
                self.git_editor.clone(),
            ),
            ASK_MERGE_NO_COMMIT => exec::merge_with(
                root,
                rev,
                "--no-commit",
                &self.menus.flags_for(Popup::Merge),
                None,
            ),
            ASK_MERGE_SQUASH => exec::merge_with(
                root,
                rev,
                "--squash",
                &self.menus.flags_for(Popup::Merge),
                None,
            ),
            ASK_BRANCH_RENAME => exec::branch_rename(root, rev),
            ASK_SPIN_OFF => return self.spin_off(root, rev),
            ASK_DIFF_RANGE => exec::diff_all(root, false, Some(rev)),
            // What the branch has done since it left the other, as a pull
            // request would show it.
            ASK_DIFF_BRANCH => match Rev::parse(&format!("{}...HEAD", rev.as_str())) {
                Ok(range) => exec::diff_all(root, false, Some(&range)),
                Err(_) => return EditorOutcome::Consumed,
            },
            ASK_SHOW_COMMIT => exec::show_commit(root, rev),
            ASK_REBASE => return self.interactive_rebase(root, rev.as_str()),
            ASK_FIXUP => return self.fixup_of(root, rev, false),
            ASK_LOG_OTHER => return self.log_of(root, LogScope::Other(rev.clone()), &[]),
            ASK_INSTANT_FIXUP => return self.fixup_of(root, rev, true),
            ASK_RESET_HARD => exec::reset(root, ResetMode::Hard, rev),
            ASK_RESET_INDEX => exec::reset_index(root, rev),
            ASK_RESET_WORKTREE => exec::reset_worktree(root, rev),
            ASK_RESET_MIXED => exec::reset(root, ResetMode::Mixed, rev),
            ASK_RESET_SOFT => exec::reset(root, ResetMode::Soft, rev),
            ASK_REVERT => exec::revert(root, rev),
            ASK_TAG_CREATE => exec::tag_create(root, rev),
            ASK_TAG_DELETE => exec::tag_delete(root, rev),
            _ => return EditorOutcome::Consumed,
        };
        EditorOutcome::Job(job)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a list of `kind` says before anything is typed into its filter.
fn placeholder_for(kind: exec::Candidates) -> &'static str {
    match kind {
        exec::Candidates::Branches | exec::Candidates::LocalBranches => "Branch name",
        exec::Candidates::RemoteBranches => "Remote branch name",
        exec::Candidates::Remotes => "Remote name",
        exec::Candidates::Tags => "Tag name",
    }
}

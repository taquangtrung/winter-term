//! The status view's keys: what each key does over the status, over the
//! output that replaces it, and as the second key of a menu.
//!
//! # Magit's keys, as evil-collection has them beside Vim's
//!
//! The view keeps magit's letters wherever Vim gives a list of rows nothing
//! better to do with them, and moves the rest as evil-collection-magit does:
//! `b` branch, `B` bisect, `M` remote, `p` push beside `P`; `x` discards and
//! `o` resets HEAD at the cursor; revert moves to `_` (`V` selects) and the
//! stash to `Z`, with the worktree on `%`. Three letters open small menus as
//! vim's prefixes: `g` jumps (`gs` staged, `gu` unstaged, `gn` untracked,
//! `gz` stashes, `gc` recent commits, `gj` `gk` the next and previous entry,
//! `gg` the top) and re-reads (`gr`); `y` copies (`yy` the line, `ys` the
//! hash or path, `yr` the branches and tags); `z` folds (`za` `zo` `zc`) and
//! scrolls (`zz` `zt` `zb`). `]` and `[` step between sections. `C-l` stays
//! the log menu.
//!
//! The row motions (`j` `k`, `gg` `G`, the paging chords, `H` `L`) come from
//! the shared layer (`model::vim::nav`); `h` `l`, `0` `^` `$`, and `w` `e`
//! move the column cursor the window keeps on every editor's cursor row,
//! where `b` `B` and `M` are magit's here; `v` and `V` select from there, and
//! `s` `u` `x` over a selection stage, unstage, or discard the lines in it.

use crate::exec::{
    self, ApplyTarget, CommitMode, LogScope, Pathspec, ResetMode, Rev, SequenceStep,
};
use winter_model::editor::{EditorMenuItem, EditorOutcome, JobRequest, PaletteCommand};
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed};
use winter_model::input::{CursorMove, Key, KeyCode, Mods};
use winter_model::vim::nav::{VimKey, VimNav};

use super::notice::GitNotice;
use super::output::repaint_commit;
use super::popup::{Popup, PopupState};
use super::requests::Asked;
use super::rows::Item;
use super::{
    ASK_BRANCH_CHECKOUT, ASK_BRANCH_CREATE, ASK_BRANCH_CREATE_HERE, ASK_BRANCH_DELETE,
    ASK_BRANCH_DELETE_FORCE, ASK_BRANCH_DELETE_REMOTE, ASK_BRANCH_RENAME, ASK_CHERRY_PICK,
    ASK_CUSTOM, ASK_DIFF_BRANCH, ASK_DIFF_RANGE, ASK_DIFF_REV, ASK_FETCH_REMOTE, ASK_LOG_OTHER,
    ASK_LOG_PICKAXE, ASK_LOG_REGEX, ASK_MERGE, ASK_MERGE_EDIT, ASK_MERGE_NO_COMMIT,
    ASK_MERGE_SQUASH, ASK_PULL_FROM, ASK_REMOTE_ADD, ASK_REMOTE_PRUNE, ASK_REMOTE_REMOVE,
    ASK_RESET_HARD, ASK_RESET_INDEX, ASK_RESET_MIXED, ASK_RESET_SOFT, ASK_RESET_WORKTREE,
    ASK_REVERT, ASK_SHOW_COMMIT, ASK_SPIN_OFF, ASK_STASH, ASK_SUBMODULE_ADD, ASK_SUBMODULE_DEINIT,
    ASK_TAG_CREATE, ASK_TAG_DELETE, ASK_WORKTREE_ADD, ASK_WORKTREE_REMOVE, Discard, GitEditor,
    LOG_PAGE, UPSTREAM,
};
use crate::parse::Section;

// ========================================================================
// Constants
// ========================================================================

/// The status view's own keys, ahead of the shared motions.
/// The sections `Help: Available Shortcut Keys` cuts the status view's shortcut keys into,
/// each by the id of its first entry.
pub(super) const STATUS_SECTIONS: [(&str, &str); 7] = [
    ("open", "Git: Open and Fold"),
    ("stage_target", "Git: Stage"),
    ("commit_in_editor", "Git: Commit and Sync"),
    ("more_commits", "Git: Inspect"),
    ("next_section", "Git: Move"),
    ("menu_log", "Git: Menus"),
    ("reset_here", "Git: Other"),
];

/// The status view's entries the palette lists, by id, under their titles:
/// those that act on the repository or the row in front, and the menus. The
/// motions, the folds, and the jumps stay keys alone.
pub(super) const STATUS_PALETTE: [(&str, &str); 37] = [
    ("stage_target", "Git: Stage"),
    ("stage_everything", "Git: Stage Everything"),
    ("unstage_target", "Git: Unstage"),
    ("unstage_everything", "Git: Unstage Everything"),
    ("stage_all", "Git: Stage All Changed and Untracked Files"),
    ("stage_untracked", "Git: Stage Untracked Files"),
    ("discard", "Git: Discard"),
    ("apply_index", "Git: Apply Changes"),
    ("apply_index_reverse", "Git: Reverse Changes"),
    ("commit_in_editor", "Git: Commit Staged"),
    ("quick_push", "Git: Quick Push"),
    ("quick_pull", "Git: Quick Pull"),
    ("push", "Git: Push…"),
    ("pull", "Git: Pull…"),
    ("fetch", "Git: Fetch…"),
    ("custom", "Git: Run a Git Command"),
    ("open_external", "Git: Open File in $EDITOR"),
    ("blame", "Git: Blame File"),
    ("diff_tool", "Git: Compare File with HEAD"),
    ("reset_here", "Git: Reset HEAD to Cursor"),
    ("more_commits", "Git: Show More Commits"),
    ("menu_yank", "Git: Copy…"),
    ("menu_log", "Git: Log…"),
    ("menu_branch", "Git: Branch…"),
    ("menu_commit", "Git: Commit…"),
    ("menu_diff", "Git: Diff…"),
    ("menu_ignore", "Git: Ignore…"),
    ("menu_merge", "Git: Merge…"),
    ("menu_rebase", "Git: Rebase…"),
    ("menu_tag", "Git: Tag…"),
    ("menu_stash", "Git: Stash…"),
    ("menu_cherry_pick", "Git: Cherry-pick…"),
    ("menu_bisect", "Git: Bisect…"),
    ("menu_remote", "Git: Remote…"),
    ("menu_reset", "Git: Reset…"),
    ("menu_revert", "Git: Revert…"),
    ("menu_worktree", "Git: Worktree…"),
];

pub(super) const STATUS_KEYS: KeyTable<Act> = KeyTable {
    block: "git",
    bindings: &[
        Binding {
            action: Act::Open,
            id: "open",
            keys: &["RET"],
            label: "Open the file, read the commit or stash",
        },
        Binding {
            action: Act::OpenExternal,
            id: "open_external",
            keys: &["C-o"],
            label: "Open the file in $EDITOR",
        },
        // `.` is "this one": what can be done with the file the cursor is
        // already on, without recalling which key each of them was.
        Binding {
            action: Act::Menu(Popup::File),
            id: "menu_file",
            keys: &["."],
            label: "File: what can be done with the file here",
        },
        Binding {
            action: Act::ToggleFold,
            id: "toggle_fold",
            keys: &["TAB"],
            label: "Fold the section, show a file's diff",
        },
        Binding {
            action: Act::ToggleFoldAll,
            id: "toggle_fold_all",
            keys: &["S-TAB"],
            label: "Show or hide every file's diff",
        },
        Binding {
            action: Act::Stage(false),
            id: "stage_target",
            keys: &["s"],
            label: "Stage the target",
        },
        Binding {
            action: Act::Stage(true),
            id: "stage_everything",
            keys: &["S"],
            label: "Stage everything",
        },
        Binding {
            action: Act::Unstage(false),
            id: "unstage_target",
            keys: &["u"],
            label: "Unstage the target",
        },
        Binding {
            action: Act::Unstage(true),
            id: "unstage_everything",
            keys: &["U"],
            label: "Unstage everything",
        },
        Binding {
            action: Act::Discard,
            id: "discard",
            keys: &["x"],
            label: "Discard the target, or drop the stash, after confirming",
        },
        Binding {
            action: Act::Apply(ApplyTarget::Index),
            id: "apply_index",
            keys: &["a"],
            label: "Apply the hunk, the stash, or the commit's changes",
        },
        Binding {
            action: Act::Apply(ApplyTarget::IndexReverse),
            id: "apply_index_reverse",
            keys: &["-"],
            label: "Reverse the hunk, or the commit's changes",
        },
        Binding {
            action: Act::Menu(Popup::Yank),
            id: "menu_yank",
            keys: &["y"],
            label: "Yank…",
        },
        Binding {
            action: Act::StageAll,
            id: "stage_all",
            keys: &["C-S-s"],
            label: "Stage all changed and untracked files listed",
        },
        Binding {
            action: Act::StageUntracked,
            id: "stage_untracked",
            keys: &[],
            label: "Stage every untracked file",
        },
        Binding {
            action: Act::CommitInEditor,
            id: "commit_in_editor",
            keys: &["C-S-c"],
            label: "Commit what is staged, in the editor",
        },
        Binding {
            action: Act::Push,
            id: "push",
            keys: &["P", "p"],
            label: "Push…",
        },
        Binding {
            action: Act::QuickPush,
            id: "quick_push",
            keys: &["C-S-p"],
            label: "Quick push: to the tracked remote, else origin",
        },
        Binding {
            action: Act::Pull,
            id: "pull",
            keys: &["F"],
            label: "Pull…",
        },
        Binding {
            action: Act::QuickPull,
            id: "quick_pull",
            keys: &["C-S-M-f"],
            label: "Quick pull: from the tracked branch, else origin",
        },
        Binding {
            action: Act::Fetch,
            id: "fetch",
            keys: &["f"],
            label: "Fetch…",
        },
        // The load-more key of a log, for the recent commits listed here.
        Binding {
            action: Act::MoreCommits,
            id: "more_commits",
            keys: &["+"],
            label: "Show more of the recent commits, or of a section's files",
        },
        Binding {
            action: Act::Custom,
            id: "custom",
            keys: &["!"],
            label: "Run any git command",
        },
        Binding {
            action: Act::Blame,
            id: "blame",
            keys: &["M-b"],
            label: "Blame the file",
        },
        // magit's ediff, on dired's compare key `=` (magit's `e` and `E` are
        // the motions along a row here): the file as the last commit has it
        // against the working tree, in the diff tool, where the working tree's
        // side is edited.
        Binding {
            action: Act::DiffTool,
            id: "diff_tool",
            keys: &["="],
            label: "Compare the file with HEAD in the diff tool",
        },
        Binding {
            action: Act::NextEntity(true),
            id: "next_section",
            keys: &["]"],
            label: "Next section",
        },
        Binding {
            action: Act::NextEntity(false),
            id: "previous_section",
            keys: &["["],
            label: "Previous section",
        },
        Binding {
            action: Act::Menu(Popup::Jump),
            id: "menu_jump",
            keys: &["g"],
            label: "Jump…",
        },
        Binding {
            action: Act::Menu(Popup::Fold),
            id: "menu_fold",
            keys: &["z"],
            label: "Fold…",
        },
        Binding {
            action: Act::Menu(Popup::Log),
            id: "menu_log",
            keys: &["C-l"],
            label: "Log…",
        },
        // Menus, each opening on the key it does in the configured keymap.
        Binding {
            action: Act::Menu(Popup::Branch),
            id: "menu_branch",
            keys: &["b"],
            label: "Branch…",
        },
        Binding {
            action: Act::Menu(Popup::Commit),
            id: "menu_commit",
            keys: &["c"],
            label: "Commit…",
        },
        Binding {
            action: Act::Menu(Popup::Diff),
            id: "menu_diff",
            keys: &["d"],
            label: "Diff…",
        },
        Binding {
            action: Act::Menu(Popup::Ignore),
            id: "menu_ignore",
            keys: &["i", "I"],
            label: "Ignore…",
        },
        Binding {
            action: Act::Menu(Popup::Merge),
            id: "menu_merge",
            keys: &["m"],
            label: "Merge…",
        },
        Binding {
            action: Act::Menu(Popup::Rebase),
            id: "menu_rebase",
            keys: &["r"],
            label: "Rebase…",
        },
        Binding {
            action: Act::Menu(Popup::Tag),
            id: "menu_tag",
            keys: &["t"],
            label: "Tag…",
        },
        Binding {
            action: Act::Menu(Popup::Stash),
            id: "menu_stash",
            keys: &["Z"],
            label: "Stash…",
        },
        Binding {
            action: Act::Menu(Popup::CherryPick),
            id: "menu_cherry_pick",
            keys: &["A"],
            label: "Cherry-pick…",
        },
        Binding {
            action: Act::Menu(Popup::Bisect),
            id: "menu_bisect",
            keys: &["B"],
            label: "Bisect…",
        },
        Binding {
            action: Act::Menu(Popup::Remote),
            id: "menu_remote",
            keys: &["M"],
            label: "Remote…",
        },
        Binding {
            action: Act::Menu(Popup::Reset),
            id: "menu_reset",
            keys: &["O"],
            label: "Reset…",
        },
        Binding {
            action: Act::Menu(Popup::Revert),
            id: "menu_revert",
            keys: &["_"],
            label: "Revert…",
        },
        Binding {
            action: Act::Menu(Popup::Worktree),
            id: "menu_worktree",
            keys: &["%"],
            label: "Worktree…",
        },
        // Magit's key for its submodule menu.
        Binding {
            action: Act::Menu(Popup::Submodule),
            id: "menu_submodule",
            keys: &["'"],
            label: "Submodule…",
        },
        // Reset to a revision, straight from the cursor: the keymap's direct
        // mixed-reset key.
        Binding {
            action: Act::ResetHere,
            id: "reset_here",
            keys: &["o"],
            label: "Reset HEAD to the cursor, mixed",
        },
        Binding {
            action: Act::Refresh,
            id: "refresh",
            keys: &["C-r"],
            label: "Read Again",
        },
    ],
    configurable: true,
    title: "Git",
};

/// The keys while output (a commit, the log, blame) fills the view.
pub(super) const OUTPUT_KEYS: KeyTable<Act> = KeyTable {
    block: "git.output",
    bindings: &[
        Binding {
            action: Act::Open,
            id: "open",
            keys: &["RET"],
            label: "Open the file the row belongs to, read the commit, or the branch's log",
        },
        Binding {
            action: Act::OpenExternal,
            id: "open_external",
            keys: &["C-o"],
            label: "Open that file in $EDITOR",
        },
        Binding {
            action: Act::Discard,
            id: "discard",
            keys: &["x"],
            label: "Delete the branch or tag, after confirming",
        },
        Binding {
            action: Act::Down,
            id: "down",
            keys: &["j", "<down>"],
            label: "Down",
        },
        Binding {
            action: Act::Up,
            id: "up",
            keys: &["k", "<up>"],
            label: "Up",
        },
        Binding {
            action: Act::First,
            id: "first",
            keys: &["<home>"],
            label: "Top",
        },
        Binding {
            action: Act::Last,
            id: "last",
            keys: &["<end>"],
            label: "Bottom",
        },
        // A log's commits reword and rebase the way the status view's do: `c w`
        // and `r i` act on the commit at point.
        Binding {
            action: Act::Menu(Popup::Commit),
            id: "menu_commit",
            keys: &["c"],
            label: "Commit…",
        },
        Binding {
            action: Act::Menu(Popup::Rebase),
            id: "menu_rebase",
            keys: &["r"],
            label: "Rebase…",
        },
        // The keymap's load-more key, which only a log can answer.
        Binding {
            action: Act::MoreCommits,
            id: "more_commits",
            keys: &["+"],
            label: "Show more of the log",
        },
        Binding {
            action: Act::Yank,
            id: "yank",
            keys: &["y"],
            label: "Copy the first word of the line",
        },
        Binding {
            action: Act::ToggleFoldAll,
            id: "toggle_fold_all",
            keys: &["S-TAB"],
            label: "Fold or unfold the whole commit",
        },
        Binding {
            action: Act::ToggleFold,
            id: "toggle_fold",
            keys: &["TAB"],
            label: "Fold or unfold the file or hunk",
        },
        Binding {
            action: Act::Back,
            id: "back",
            keys: &["q", "ESC"],
            label: "Back to the status",
        },
        Binding {
            action: Act::Refresh,
            id: "refresh",
            keys: &["C-r"],
            label: "Read Again",
        },
    ],
    configurable: true,
    title: "Git: Output",
};

/// The search keys, offered to both views before their own keys so that one
/// query walks whichever rows are showing.
pub(super) const SEARCH_KEYS: KeyTable<Act> = KeyTable {
    block: "git.search",
    bindings: &[
        Binding {
            action: Act::Search,
            id: "search",
            keys: &["/"],
            label: "Search the view",
        },
        Binding {
            action: Act::SearchStep(true),
            id: "next_match",
            keys: &["n"],
            label: "Next match",
        },
        Binding {
            action: Act::SearchStep(false),
            id: "previous_match",
            keys: &["N"],
            label: "Previous match",
        },
    ],
    configurable: true,
    title: "Git: Search",
};

/// Every key table of this surface, for the Keys editor to list.
pub const KEY_TABLES: &[&dyn Listed] = &[&STATUS_KEYS, &OUTPUT_KEYS, &SEARCH_KEYS];

// ========================================================================
// Data Structures
// ========================================================================

/// What a key of the view's own does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Act {
    Apply(ApplyTarget),
    /// The file at point against `HEAD`, in the diff tool.
    DiffTool,
    Back,
    Blame,
    CommitInEditor,
    Custom,
    Discard,
    Down,
    Fetch,
    First,
    Last,
    Menu(Popup),
    MoreCommits,
    /// The next entry when set, else the previous one.
    NextEntity(bool),
    Open,
    OpenExternal,
    Pull,
    Push,
    QuickPull,
    QuickPush,
    /// Read what the view shows again.
    Refresh,
    ResetHere,
    Search,
    /// The next match when set, else the previous one.
    SearchStep(bool),
    /// Stage the target, or everything when set.
    Stage(bool),
    StageAll,
    StageUntracked,
    ToggleFold,
    ToggleFoldAll,
    /// Unstage the target, or everything when set.
    Unstage(bool),
    Up,
    /// Copy the first word of the output line.
    Yank,
}

// ========================================================================
// Functions
// ========================================================================

/// A menu entry over a row: its key from the status table, under a name that
/// says what it does to that kind of row.
pub(super) fn menu_item(act: Act, label: &str) -> Option<EditorMenuItem> {
    table::menu_entry(&STATUS_KEYS, act).map(|(key, _)| EditorMenuItem::new(key, label))
}

/// A menu entry run by `choice` in the view's own menu `popup`: the key that
/// opens the menu, from the status table, and then the choice.
pub(super) fn menu_choice(popup: Popup, choice: char, label: &str) -> Option<EditorMenuItem> {
    table::menu_entry(&STATUS_KEYS, Act::Menu(popup))
        .map(|(key, _)| EditorMenuItem::typed(vec![key, Key::plain(KeyCode::Char(choice))], label))
}

// ========================================================================
// GitEditor: keys
// ========================================================================

impl GitEditor {
    /// One key over whichever view is up: the open menu first, then the
    /// output, then the status view's own keys.
    pub(super) fn dispatch_key(&mut self, key: &Key) -> EditorOutcome {
        self.release_wheel();
        if let Some(state) = self.menus.current_state() {
            return self.dispatch_popup_key(state.popup(), key);
        }
        // A chord with Space may arrive as the character it types.
        let key = &match key.code {
            // key-exact: rewrites the code alone, keeping every modifier
            KeyCode::Char(' ') => Key {
                code: KeyCode::Space,
                ..*key
            },
            _ => *key,
        };
        if self.output.is_some() {
            return self.on_output_key(key);
        }
        if let Some(outcome) = self.on_search_key(key) {
            return outcome;
        }
        match table::find(&STATUS_KEYS, key).and_then(|act| self.on_status_act(act)) {
            Some(outcome) => outcome,
            // Everything unclaimed falls through to the shared Vim motion
            // layer, whose motions this view interprets over its rows; the
            // window keeps the rest.
            None => match self.nav.row_key(key) {
                VimKey::Motion(motion) => {
                    self.apply_motion(motion);
                    EditorOutcome::Consumed
                }
                VimKey::Pending => EditorOutcome::Consumed,
                VimKey::Unhandled => EditorOutcome::Ignored,
            },
        }
    }

    /// Every key the view answers in the state it is in.
    pub(super) fn key_help(&self) -> Vec<KeyHelp> {
        let mut rows = match self.output {
            Some(_) => table::help(&OUTPUT_KEYS),
            None => table::help_in_sections(&STATUS_KEYS, &STATUS_SECTIONS),
        };
        rows.extend(table::help(&SEARCH_KEYS));
        if self.output.is_none() {
            rows.extend(VimNav::help());
        }
        rows
    }

    /// The status view's commands the palette lists, while the status is
    /// up: an output in its place answers none of them.
    pub(super) fn palette(&self) -> Vec<PaletteCommand> {
        match self.output {
            Some(_) => Vec::new(),
            None => PaletteCommand::from_table(&STATUS_KEYS, &STATUS_PALETTE),
        }
    }

    /// Run the status view's entry named `id`, as the palette does, as its
    /// key would. `None` for an id the status view does not hold, or while
    /// an output is up in its place.
    pub(super) fn run_status_entry(&mut self, id: &str) -> Option<EditorOutcome> {
        if self.output.is_some() {
            return None;
        }
        let act = table::action_by_id(&STATUS_KEYS, id)?;
        Some(self.on_status_act(act).unwrap_or(EditorOutcome::Consumed))
    }

    /// Do what a key of the status view's own asks. `None` for a key with
    /// nothing to do here, which then reaches the motion layer.
    fn on_status_act(&mut self, act: Act) -> Option<EditorOutcome> {
        let outcome = match act {
            Act::Open => self.open_or_read(),
            Act::OpenExternal => self.open_external(),
            Act::Menu(Popup::File) => match self.path_at_cursor() {
                Some(_) => self.open_popup(Popup::File),
                None => {
                    self.notice = Some(GitNotice::NoFile);
                    EditorOutcome::Consumed
                }
            },
            Act::Menu(popup) => self.open_popup(popup),
            Act::ToggleFold => self.toggle_fold(),
            Act::ToggleFoldAll => self.toggle_fold_all(),
            Act::Stage(all) => self.stage(all),
            Act::Unstage(all) => self.unstage(all),
            Act::Discard => self.ask_discard(),
            Act::Apply(target) => self.apply_at_point(target),
            Act::StageAll => self.stage_all(),
            Act::StageUntracked => self.stage_untracked(),
            Act::CommitInEditor => self.commit_in_editor(),
            Act::Push => self.push(),
            Act::QuickPush => self.quick_push(),
            Act::Pull => self.open_popup(Popup::Pull),
            Act::QuickPull => self.quick_pull(),
            Act::Fetch => self.open_popup(Popup::Fetch),
            Act::MoreCommits if self.is_on_more_files() => self.show_more_files(),
            Act::MoreCommits if self.repo.more_commits => {
                self.recent_count += LOG_PAGE;
                match &self.repo.root {
                    Some(root) => EditorOutcome::Job(exec::recent_log(root, self.recent_count)),
                    None => EditorOutcome::Consumed,
                }
            }
            Act::MoreCommits => return None,
            Act::Custom => self.ask(ASK_CUSTOM, "git "),
            Act::Blame => self.blame_at_point(),
            Act::DiffTool => self.diff_tool_at_point(),
            Act::NextEntity(forward) => {
                self.move_to_entity(forward);
                EditorOutcome::Consumed
            }
            Act::ResetHere => self.reset_at_point(ResetMode::Mixed),
            Act::Refresh => self.reread(),
            // The search keys are read before this, and the rest are the
            // output view's.
            Act::Search
            | Act::SearchStep(_)
            | Act::Back
            | Act::Down
            | Act::Up
            | Act::First
            | Act::Last
            | Act::Yank => return None,
        };
        Some(outcome)
    }

    /// `Enter` over the status: anything that belongs to a file opens that
    /// file, and a commit or a stash, which have none, are read instead.
    pub(super) fn open_or_read(&mut self) -> EditorOutcome {
        match self.selected().map(|row| row.item.clone()) {
            // Anything that belongs to a file opens that file: a path in a
            // section, a hunk of its diff, and the same two inside the
            // patch a commit is being read as.
            Some(Item::File(_))
            | Some(Item::Hunk(_))
            | Some(Item::CommitFile(_))
            | Some(Item::CommitHunk(_, _)) => self.open_at_point(),
            Some(Item::MoreFiles(_)) => self.show_more_files(),
            // A commit has no file to open, so Enter reads it instead:
            // what it changed, and the patch that changed it.
            Some(Item::Commit(hash)) => match (self.repo.root.clone(), Rev::parse(&hash)) {
                (Some(root), Ok(rev)) => EditorOutcome::Job(exec::show_commit(&root, &rev)),
                _ => EditorOutcome::Consumed,
            },
            // A stash reads as the diff it holds, the way a commit reads
            // as the patch it is.
            Some(Item::Stash(index)) => {
                let stash = self
                    .repo
                    .stashes
                    .get(index)
                    .map(|stash| Rev::parse(&stash.name));
                match (self.repo.root.clone(), stash) {
                    (Some(root), Some(Ok(name))) => {
                        EditorOutcome::Job(exec::stash_show(&root, &name))
                    }
                    _ => EditorOutcome::Consumed,
                }
            }
            _ => EditorOutcome::Consumed,
        }
    }

    /// The search keys, offered to both views before their own keys so that one
    /// query walks whichever rows are showing. `None` for anything else.
    pub(super) fn on_search_key(&mut self, key: &Key) -> Option<EditorOutcome> {
        match table::find(&SEARCH_KEYS, key)? {
            Act::Search => Some(self.ask_search()),
            Act::SearchStep(forward) => Some(self.search_step(forward)),
            _ => None,
        }
    }

    /// Keys while output fills the view: move, ask for more, or go back.
    pub(super) fn on_output_key(&mut self, key: &Key) -> EditorOutcome {
        if let Some(outcome) = self.on_search_key(key) {
            return outcome;
        }
        let Some(act) = table::find(&OUTPUT_KEYS, key) else {
            // Everything unclaimed falls through to the shared Vim layer for
            // the motions between rows (`gg`, `G`, the paging chords, `H`
            // `M` `L`); the ones along a row are the window's column cursor's.
            let step = self.nav.row_key(key);
            let Some(output) = self.output.as_mut() else {
                return EditorOutcome::Consumed;
            };
            return match step {
                VimKey::Motion(motion) => {
                    output.list.apply_motion(motion);
                    EditorOutcome::Consumed
                }
                VimKey::Pending => EditorOutcome::Consumed,
                VimKey::Unhandled => EditorOutcome::Ignored,
            };
        };
        // A row of a commit's patch belongs to a file the same way a row of
        // the status view does, so it opens the same way, and a log's commit
        // is read as the status's is. A view whose rows stand for nothing (a
        // blame) keeps the key.
        match act {
            Act::Menu(popup) => return self.open_popup(popup),
            Act::Discard => return self.ask_delete_ref(),
            Act::Open => {
                if let Some(target) = self.file_at_point() {
                    return EditorOutcome::OpenPath(target);
                }
                // A branch or a tag is read as its log.
                if let Some(entry) = self.ref_at_cursor() {
                    return match (self.repo.root.clone(), Rev::parse(&entry.name)) {
                        (Some(root), Ok(rev)) => self.log_of(&root, LogScope::Other(rev), &[]),
                        _ => EditorOutcome::Consumed,
                    };
                }
                let commit = self
                    .output
                    .as_ref()
                    .and_then(|output| output.rows.get(output.list.cursor()))
                    .and_then(|row| match &row.item {
                        Item::Commit(hash) => Rev::parse(hash).ok(),
                        _ => None,
                    });
                if let (Some(rev), Some(root)) = (commit, self.repo.root.as_ref()) {
                    return EditorOutcome::Job(exec::show_commit(root, &rev));
                }
            }
            Act::OpenExternal => {
                if let Some(target) = self.file_at_point() {
                    return EditorOutcome::SpawnEditor(target);
                }
            }
            _ => {}
        }
        let Some(output) = self.output.as_mut() else {
            return EditorOutcome::Consumed;
        };
        let motion = match act {
            Act::Down => Some(CursorMove::Down),
            Act::Up => Some(CursorMove::Up),
            Act::First => Some(CursorMove::Top),
            Act::Last => Some(CursorMove::Bottom),
            _ => None,
        };
        if let Some(motion) = motion {
            output.list.apply_motion(motion);
            return EditorOutcome::Consumed;
        }
        match act {
            // More of the same log, whatever it is a log of.
            Act::MoreCommits if output.more => {
                self.log_count += LOG_PAGE;
                match self.view.clone() {
                    Some(JobRequest::Command(request)) if request.tag == exec::TAG_LOG_VIEW => {
                        EditorOutcome::Job(JobRequest::Command(exec::with_log_count(
                            request,
                            self.log_count,
                        )))
                    }
                    _ => EditorOutcome::Consumed,
                }
            }
            Act::Yank => {
                let line = output
                    .lines
                    .get(output.list.cursor())
                    .cloned()
                    .unwrap_or_default();
                let value = line.split_whitespace().next().unwrap_or("").to_string();
                if value.is_empty() {
                    EditorOutcome::Consumed
                } else {
                    EditorOutcome::Yank(value)
                }
            }
            // Fold or unfold the whole commit at once, every file and every
            // hunk, the same key that shows or hides every diff of the status.
            // Anything folded means the view is part-way shut, so the key
            // opens all of it; nothing folded means it shuts every file down
            // to its band, which is the commit read as a list of what it
            // touched, and every hunk with it, so a file opened again shows
            // its hunks' headers first.
            Act::ToggleFoldAll => {
                let Some(hunks) = output.commit.as_ref().map(|commit| {
                    commit
                        .files
                        .iter()
                        .map(|file| file.hunks.len())
                        .collect::<Vec<_>>()
                }) else {
                    // No commit, so nothing foldable: a log, a blame, or a
                    // diff is the lines it came back as.
                    return EditorOutcome::Consumed;
                };
                let open = !output.changes_shut
                    && output.folded_files.is_empty()
                    && output.folded_hunks.is_empty();
                output.changes_shut = false;
                output.folded_files.clear();
                output.folded_hunks.clear();
                if open {
                    // Shut to the file list rather than to the heading: the
                    // list of what the commit touched is what a shut commit is
                    // read for, and the heading alone says nothing.
                    output.folded_files.extend(0..hunks.len());
                    output.folded_hunks.extend(
                        hunks
                            .iter()
                            .enumerate()
                            .flat_map(|(file, &count)| (0..count).map(move |hunk| (file, hunk))),
                    );
                }
                repaint_commit(output);
                EditorOutcome::Consumed
            }
            // Fold or unfold what the cursor is on. A file row shuts its whole
            // diff away; a hunk row shuts the hunk's body but keeps the header,
            // so the file still says what it contains.
            Act::ToggleFold => {
                match output
                    .rows
                    .get(output.list.cursor())
                    .map(|row| row.item.clone())
                {
                    Some(Item::CommitChanges) => output.changes_shut = !output.changes_shut,
                    Some(Item::CommitFile(file)) => {
                        if !output.folded_files.remove(&file) {
                            output.folded_files.insert(file);
                        }
                    }
                    Some(Item::CommitHunk(file, hunk)) => {
                        if !output.folded_hunks.remove(&(file, hunk)) {
                            output.folded_hunks.insert((file, hunk));
                        }
                    }
                    // Nothing foldable under the cursor.
                    _ => return EditorOutcome::Consumed,
                }
                // The cursor stays on the row it was on: folding a file leaves
                // its band in place, so the reader does not lose their spot.
                repaint_commit(output);
                EditorOutcome::Consumed
            }
            // Back at the status, it is read again at once: what changed while
            // a log or a commit was up was waited out, not read.
            // A comparison, and a view in a tab of its own, have no status
            // to go back to: leaving one closes its tab, which goes back to
            // the tab it was opened from.
            Act::Back if self.comparison.is_some() || self.view_tab => EditorOutcome::Close,
            Act::Back => {
                self.output = None;
                self.view = None;
                self.refresh()
            }
            Act::Refresh => self.reread(),
            _ => EditorOutcome::Ignored,
        }
    }

    /// Helper to toggle a switch item in an action menu.
    fn toggle_switch_item(&mut self, popup: Popup, sw: &winter_model::view::ActionMenuSwitch) {
        if popup == Popup::PushOptions {
            if let Some(ch) = sw.key.chars().next()
                && let Some(menu) = self.menus.push.as_mut()
            {
                menu.toggle(ch);
            }
        } else if let Some(ch) = sw.key.strip_prefix('-').and_then(|s| s.chars().next()) {
            self.menus.toggle_switch(popup, ch);
        }
    }

    /// Route a key while an action menu is open: arrow keys and
    /// `C-n`/`C-p` navigate the items, `RET`/`Space` activates or toggles the
    /// selected item, and direct keys/hotkeys operate as usual.
    fn dispatch_popup_key(&mut self, popup: Popup, key: &Key) -> EditorOutcome {
        let (commands, switches) = self.action_menu_items(popup);
        let total = switches.len() + commands.len();
        let chord = key.chord();

        // 1. Move selection down (ArrowDown, Ctrl-n)
        if chord == (Mods::NONE, KeyCode::Down) || chord == (Mods::CTRL, KeyCode::Char('n')) {
            if total > 0 && self.menus.selected + 1 < total {
                self.menus.selected += 1;
            }
            return EditorOutcome::Consumed;
        }

        // 2. Move selection up (ArrowUp, Ctrl-p)
        if chord == (Mods::NONE, KeyCode::Up) || chord == (Mods::CTRL, KeyCode::Char('p')) {
            self.menus.selected = self.menus.selected.saturating_sub(1);
            return EditorOutcome::Consumed;
        }

        // 3. Dismiss popup (Escape, Ctrl-g): pops current level of popup stack
        if chord == (Mods::NONE, KeyCode::Escape) || chord == (Mods::CTRL, KeyCode::Char('g')) {
            return self.pop_popup();
        }

        // 4. In child popup, Enter returns to parent popup (RET back to ...)
        if chord == (Mods::NONE, KeyCode::Enter) && self.menus.is_child_popup() {
            return self.pop_popup();
        }

        // 5. Activate selected item (Enter or Space)
        if chord == (Mods::NONE, KeyCode::Enter) || chord == (Mods::NONE, KeyCode::Space) {
            if total == 0 {
                return EditorOutcome::Consumed;
            }
            let sel = self.menus.selected.min(total - 1);
            if sel < switches.len() {
                let sw = &switches[sel];
                self.toggle_switch_item(popup, sw);
                if self.menus.is_child_popup() {
                    return self.pop_popup();
                }
                return EditorOutcome::Consumed;
            } else {
                let cmd_idx = sel - switches.len();
                let cmd = &commands[cmd_idx];
                if cmd.key == "RET" {
                    if self.menus.is_child_popup() {
                        return self.pop_popup();
                    }
                    return self.on_popup_key(popup, KeyCode::Enter);
                } else if let Some(ch) = cmd.key.chars().next() {
                    return self.on_popup_key(popup, KeyCode::Char(ch));
                }
                return EditorOutcome::Consumed;
            }
        }

        // 6. Update selection on matching character before handling hotkey
        if let (Mods::NONE, KeyCode::Char(ch)) = chord {
            if let Some(i) = switches
                .iter()
                .position(|sw| sw.key == ch.to_string() || sw.key == format!("-{ch}"))
            {
                self.menus.selected = i;
            } else if let Some(j) = commands.iter().position(|cmd| cmd.key == ch.to_string()) {
                self.menus.selected = switches.len() + j;
            }
        }

        // 7. Direct key presses (single character hotkeys, dash prefix, etc.)
        match chord {
            (Mods::NONE, code) => self.on_popup_key(popup, code),
            _ => EditorOutcome::Consumed,
        }
    }

    /// Act on a choice from the open menu. An unknown key closes the menu
    /// without doing anything, so a mistyped second key is harmless.
    pub(super) fn on_popup_key(&mut self, popup: Popup, code: KeyCode) -> EditorOutcome {
        // The options menu reads `RET` too, and pops back to Push.
        if popup == Popup::PushOptions {
            return self.on_push_option_key(code);
        }
        let KeyCode::Char(choice) = code else {
            return self.pop_popup();
        };
        // `-` and a key turn a switch on or off, and the menu stays up.
        if !popup.switches().is_empty() {
            if self.menus.is_switches() {
                if choice == '-' {
                    return self.pop_popup();
                }
                if popup.switches().iter().any(|switch| switch.key == choice) {
                    self.menus.toggle_switch(popup, choice);
                    return self.pop_popup();
                }
                if popup
                    .choices()
                    .iter()
                    .any(|(cmd_key, _)| *cmd_key == choice)
                {
                    self.pop_popup();
                } else {
                    return EditorOutcome::Consumed;
                }
            } else if choice == '-' {
                return self.push_popup(PopupState::Switches(popup));
            }
        }
        if popup == Popup::Push && choice == '-' {
            return self.open_popup(Popup::PushOptions);
        }
        let Some(root) = self.repo.root.clone() else {
            self.dismiss_popup();
            return EditorOutcome::Consumed;
        };
        // Kept so a question the choice asks, turned down, puts the menus back.
        self.menus.asked_from = self.menus.stack.clone();
        self.dismiss_popup();
        match (popup, choice) {
            // A jump needs no repository: it moves within what is drawn.
            (Popup::Jump, _) => self.jump_to_section(code),
            (Popup::Fold, _) => self.fold_key(choice),
            (Popup::Yank, 'y') => self.yank_line(),
            (Popup::Yank, 's') => self.yank_at_point(),
            (Popup::Yank, 'r') => EditorOutcome::Job(exec::ref_list(&root)),
            (Popup::Push, _) => self.on_push_choice(&root, choice),
            (Popup::Branch, 'b') => {
                self.pick(ASK_BRANCH_CHECKOUT, "Checkout", exec::Candidates::Branches)
            }
            (Popup::Branch, 'c') => self.ask(ASK_BRANCH_CREATE, "Create and checkout: "),
            (Popup::Branch, 'n') => self.ask(ASK_BRANCH_CREATE_HERE, "Create branch: "),
            (Popup::Branch, 'x') => self.pick(
                ASK_BRANCH_DELETE,
                "Delete branch",
                exec::Candidates::LocalBranches,
            ),
            (Popup::Branch, 'X') => self.pick(
                ASK_BRANCH_DELETE_FORCE,
                "Delete unmerged branch",
                exec::Candidates::LocalBranches,
            ),
            (Popup::Branch, 'r') => self.pick(
                ASK_BRANCH_DELETE_REMOTE,
                "Delete remote branch",
                exec::Candidates::RemoteBranches,
            ),
            (Popup::Branch, 'm') => self.ask(ASK_BRANCH_RENAME, "Rename this branch to: "),
            (Popup::Branch, 's') => self.ask(ASK_SPIN_OFF, "Spin off a branch named: "),

            (Popup::Commit, 'c') => self.commit(&root, CommitMode::New),
            (Popup::Commit, 'a') => self.commit(&root, CommitMode::Amend),
            // On a commit, that commit's message; anywhere else, the last.
            (Popup::Commit, 'w') => match self.revision_at_cursor().map(|rev| Rev::parse(&rev)) {
                Some(Ok(commit)) => EditorOutcome::Job(exec::reword_from(&root, &commit)),
                Some(Err(_)) | None => self.commit(&root, CommitMode::Reword),
            },
            (Popup::Commit, 'e') => EditorOutcome::Job(exec::amend_keeping_message(
                &root,
                &self.menus.flags_for(Popup::Commit),
            )),
            (Popup::Commit, 'f') => self.fixup(&root, false),
            (Popup::Commit, 'F') => self.fixup(&root, true),

            (Popup::Fetch, 'u') => match self.repo.upstream_remote() {
                Some(remote) => EditorOutcome::Job(exec::fetch_remote(&root, remote)),
                None => {
                    self.notice = Some(GitNotice::NoUpstream);
                    EditorOutcome::Consumed
                }
            },
            (Popup::Fetch, 'e') => {
                self.pick(ASK_FETCH_REMOTE, "Fetch from", exec::Candidates::Remotes)
            }
            (Popup::Fetch, 'a') => EditorOutcome::Job(exec::fetch(&root)),
            (Popup::Fetch, 's') => EditorOutcome::Job(exec::fetch_with_submodules(&root)),

            (Popup::Pull, 'u') => EditorOutcome::Job(exec::pull(&root)),
            (Popup::Pull, 'm') => EditorOutcome::Job(exec::pull_merging(&root)),
            (Popup::Pull, 'e') => {
                self.pick(ASK_PULL_FROM, "Pull from", exec::Candidates::RemoteBranches)
            }

            (Popup::Merge, 'm') => self.pick(ASK_MERGE, "Merge", exec::Candidates::Branches),
            (Popup::Merge, 'e') => self.pick(
                ASK_MERGE_EDIT,
                "Merge, editing the message",
                exec::Candidates::Branches,
            ),
            (Popup::Merge, 'n') => self.pick(
                ASK_MERGE_NO_COMMIT,
                "Merge without committing",
                exec::Candidates::Branches,
            ),
            (Popup::Merge, 's') => {
                self.pick(ASK_MERGE_SQUASH, "Squash in", exec::Candidates::Branches)
            }
            (Popup::Merge, 'c') => {
                let editor = self.git_editor.clone();
                EditorOutcome::Job(exec::sequence(
                    &root,
                    "merge",
                    SequenceStep::Continue,
                    editor,
                ))
            }
            (Popup::Merge, 'x') => {
                EditorOutcome::Job(exec::sequence(&root, "merge", SequenceStep::Abort, None))
            }

            // Interactive rebase runs as a job, git waiting on the plan it
            // opens in a tab of this window.
            (Popup::Rebase, 'i') => self.rebase_interactively(&root),
            (Popup::Rebase, 'r') => self.interactive_rebase(&root, exec::rebase_start_from_root()),
            (Popup::Rebase, 'u') => match Rev::parse(UPSTREAM) {
                Ok(upstream) => {
                    let flags = self.menus.flags_for(Popup::Rebase);
                    let editor = self.git_editor.clone();
                    EditorOutcome::Job(exec::rebase(&root, &upstream, &flags, editor))
                }
                Err(_) => EditorOutcome::Consumed,
            },
            (Popup::Rebase, 'c') => {
                let editor = self.git_editor.clone();
                EditorOutcome::Job(exec::sequence(
                    &root,
                    "rebase",
                    SequenceStep::Continue,
                    editor,
                ))
            }
            (Popup::Rebase, 's') => {
                let editor = self.git_editor.clone();
                EditorOutcome::Job(exec::sequence(&root, "rebase", SequenceStep::Skip, editor))
            }
            (Popup::Rebase, 'x') => {
                EditorOutcome::Job(exec::sequence(&root, "rebase", SequenceStep::Abort, None))
            }

            (Popup::Stash, 'z') => self.ask(ASK_STASH, "Stash message (optional): "),
            (Popup::Stash, 'i') => EditorOutcome::Job(exec::stash_push_with(&root, "--staged")),
            (Popup::Stash, 'w') => EditorOutcome::Job(exec::stash_push_with(&root, "--keep-index")),
            (Popup::Stash, 'u') => {
                EditorOutcome::Job(exec::stash_push_with(&root, "--include-untracked"))
            }
            // The stash at the cursor where there is one, as magit has it,
            // else the newest, as git does with none named.
            // Dropping cannot be taken back, so it asks first, as discarding does.
            (Popup::Stash, 'x') => {
                let newest = self
                    .repo
                    .stashes
                    .first()
                    .and_then(|stash| Rev::parse(&stash.name).ok());
                match self.stash_at_cursor().or(newest) {
                    Some(name) => {
                        self.menus.pending_discard = Some(Discard::Stash(name));
                        self.ask_discard_pending()
                    }
                    None => {
                        self.notice = Some(GitNotice::NoStashToDrop);
                        EditorOutcome::Consumed
                    }
                }
            }
            (Popup::Stash, verb @ ('p' | 'a')) => {
                EditorOutcome::Job(match (verb, self.stash_at_cursor()) {
                    ('p', Some(name)) => exec::stash_pop(&root, &name),
                    (_, Some(name)) => exec::stash_apply(&root, &name),
                    ('p', None) => exec::stash(&root, "pop"),
                    (_, None) => exec::stash(&root, "apply"),
                })
            }
            (Popup::Stash, 'l') => EditorOutcome::Job(exec::stash_list(&root)),

            (Popup::Tag, 't') => self.ask(ASK_TAG_CREATE, "Tag name: "),
            (Popup::Tag, 'x') => self.pick(ASK_TAG_DELETE, "Delete tag", exec::Candidates::Tags),
            (Popup::Tag, 'l') => EditorOutcome::Job(exec::tag_list(&root)),

            (Popup::Remote, 'l') => EditorOutcome::Job(exec::remote_list(&root)),
            (Popup::Remote, 'a') => self.ask(ASK_REMOTE_ADD, "Remote, as `name url`: "),
            (Popup::Remote, 'x') => self.pick(
                ASK_REMOTE_REMOVE,
                "Remove remote",
                exec::Candidates::Remotes,
            ),
            (Popup::Remote, 'p') => {
                self.pick(ASK_REMOTE_PRUNE, "Prune remote", exec::Candidates::Remotes)
            }

            (Popup::CherryPick, 'a') => self.ask(ASK_CHERRY_PICK, "Cherry-pick: "),
            (Popup::CherryPick, 'c') => {
                let editor = self.git_editor.clone();
                EditorOutcome::Job(exec::sequence(
                    &root,
                    "cherry-pick",
                    SequenceStep::Continue,
                    editor,
                ))
            }
            (Popup::CherryPick, 'x') => EditorOutcome::Job(exec::sequence(
                &root,
                "cherry-pick",
                SequenceStep::Abort,
                None,
            )),

            (Popup::Revert, 'v') => self.ask(ASK_REVERT, "Revert: "),
            (Popup::Revert, 'c') => {
                let editor = self.git_editor.clone();
                EditorOutcome::Job(exec::sequence(
                    &root,
                    "revert",
                    SequenceStep::Continue,
                    editor,
                ))
            }
            (Popup::Revert, 'x') => {
                EditorOutcome::Job(exec::sequence(&root, "revert", SequenceStep::Abort, None))
            }

            // The resets that keep the files start from the commit under the
            // cursor, so squashing back to it is `O s RET`.
            (Popup::Reset, 'm') => self.ask_revision(ASK_RESET_MIXED, "Reset (mixed) to: "),
            (Popup::Reset, 's') => self.ask_revision(ASK_RESET_SOFT, "Reset (soft) to: "),
            // Hard reset throws away work with no way back, so it asks in the
            // same words as a delete, and the revision is typed, never offered.
            (Popup::Reset, 'h') => self.ask(ASK_RESET_HARD, "Reset HARD, losing everything, to: "),
            (Popup::Reset, 'i') => self.ask_revision(ASK_RESET_INDEX, "Reset the index to: "),
            (Popup::Reset, 'w') => self.ask(
                ASK_RESET_WORKTREE,
                "Reset the working tree, losing its changes, to: ",
            ),

            (Popup::Diff, 'd') => EditorOutcome::Job(exec::diff_all(&root, false, None)),
            (Popup::Diff, 's') => EditorOutcome::Job(exec::diff_all(&root, true, None)),
            (Popup::Diff, 'r') => self.ask(ASK_DIFF_REV, "Diff against: "),
            (Popup::Diff, 'R') => self.ask(ASK_DIFF_RANGE, "Diff the range (a..b): "),
            (Popup::Diff, 'b') => self.pick(
                ASK_DIFF_BRANCH,
                "Diff this branch against",
                exec::Candidates::Branches,
            ),
            (Popup::Diff, 'c') => self.ask(ASK_SHOW_COMMIT, "Read the commit: "),

            // Every file choice acts on the row the popup was opened over.
            (Popup::File, side @ ('o' | 't')) => {
                let Some(path) = self.path_at_cursor() else {
                    return EditorOutcome::Consumed;
                };
                if self.section_at_cursor() != Some(Section::Unmerged) {
                    self.notice = Some(GitNotice::NotInConflict(path.clone()));
                    return EditorOutcome::Consumed;
                }
                // Each answer stages the path its own request named, so
                // conflicts taken one after another each settle their own.
                let job = exec::resolve_conflict(&root, &Pathspec::new(path.clone()), side == 'o');
                EditorOutcome::Job(self.in_flight.ask(job, Asked::Resolve(path)))
            }
            (Popup::File, choice @ ('s' | 'u' | 'x' | 'd' | 'l' | 'b')) => {
                let Some(path) = self.path_at_cursor() else {
                    return EditorOutcome::Consumed;
                };
                match choice {
                    's' => self.stage(false),
                    'u' => self.unstage(false),
                    // Discarding cannot be taken back, so the menu asks
                    // first, the same as the key it stands for.
                    'x' => self.ask_discard(),
                    'b' => {
                        let job = exec::blame(&root, &Pathspec::new(path.clone()));
                        EditorOutcome::Job(self.in_flight.ask(job, Asked::Blame(path)))
                    }
                    'd' => self.toggle_fold(),
                    _ => self.log_of(&root, LogScope::File(Pathspec::new(path)), &[]),
                }
            }
            (Popup::Log, 'l') => self.log_of(&root, LogScope::Branch, &[]),
            (Popup::Log, 'o') => self.pick(ASK_LOG_OTHER, "Log", exec::Candidates::Branches),
            (Popup::Log, 'L') => self.log_of(&root, LogScope::LocalBranches, &[]),
            (Popup::Log, 'b') => self.log_of(&root, LogScope::Branches, &[]),
            (Popup::Log, 'a') => self.log_of(&root, LogScope::AllRefs, &[]),
            (Popup::Log, 'f') => match self.path_at_cursor() {
                Some(path) => self.log_of(&root, LogScope::File(Pathspec::new(path)), &[]),
                None => EditorOutcome::Consumed,
            },
            (Popup::Log, 'g') => self.ask(ASK_LOG_REGEX, "Log of changes matching (regex): "),
            (Popup::Log, 's') => self.ask(ASK_LOG_PICKAXE, "Log of changes adding or removing: "),

            (Popup::Ignore, 'i') => self.ignore_path(false),
            (Popup::Ignore, 'e') => self.ignore_path(true),

            (Popup::Submodule, 'l') => EditorOutcome::Job(exec::submodule_status(&root)),
            (Popup::Submodule, 'u') => EditorOutcome::Job(exec::submodule_update(&root)),
            (Popup::Submodule, 's') => EditorOutcome::Job(exec::submodule_sync(&root)),
            (Popup::Submodule, 'a') => self.ask(
                ASK_SUBMODULE_ADD,
                "Submodule URL, then a path if not its name: ",
            ),
            (Popup::Submodule, 'x') => self.ask(ASK_SUBMODULE_DEINIT, "Deinit submodule at: "),

            (Popup::Worktree, 'l') => EditorOutcome::Job(exec::worktree_list(&root)),
            (Popup::Worktree, 'a') => self.ask(ASK_WORKTREE_ADD, "Worktree path: "),
            (Popup::Worktree, 'x') => self.ask(ASK_WORKTREE_REMOVE, "Remove worktree: "),

            (Popup::Bisect, 's') => EditorOutcome::Job(exec::bisect(&root, "start")),
            (Popup::Bisect, 'g') => EditorOutcome::Job(exec::bisect(&root, "good")),
            (Popup::Bisect, 'b') => EditorOutcome::Job(exec::bisect(&root, "bad")),
            (Popup::Bisect, 'x') => EditorOutcome::Job(exec::bisect(&root, "reset")),

            _ => EditorOutcome::Consumed,
        }
    }
}

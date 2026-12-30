//! Dir: a keyboard-driven directory listing in a pane.
//!
//! - [`entry`]: what a listing is made of.
//! - [`listing`]: ordering and filtering.
//! - [`marks`]: which entries an operation acts on.
//! - `notice`: what a listing tells the user, typed until the window takes it.
//! - [`ops`]: creating, moving, copying, and deleting.
//! - [`rows`]: painting a listing.
//! - [`source`]: reading the filesystem.
//! - [`trash`]: the desktop trash deletes go to by default.
//! - [`tree`]: expanded directories and row depth.
//! - [`vcs`]: what git says about each entry listed.
//!
//! The listing itself is split by what it does: `keys` (a key press),
//! `transfer` (the operations on entries and the questions they ask), `edit`
//! (renaming in place), `sizes` (directory totals), and `view_state` (the
//! settings a restart keeps).

mod archive;
mod edit;
pub mod entry;
mod keys;
pub mod listing;
pub mod marks;
mod notice;
pub mod ops;
pub mod rows;
mod sizes;
pub mod source;
mod transfer;
pub mod trash;
pub mod tree;
pub mod vcs;
mod view_state;
mod watch;

pub use keys::KEY_TABLES;
pub use sizes::{keep_sizes_in, save_kept_sizes};
pub use watch::DirWatch;

use notice::{DirConfirmation, DirNotice};
use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use winter_field::Rows;
use winter_model::background::Background;
use winter_model::editor::Nav;
use winter_model::editor::{
    ARCHIVE_COMPRESS, ARCHIVE_EXTRACT, CommandRequest, DiffRequest, DiffText, Editor,
    EditorCommand, EditorMenuItem, EditorOutcome, EditorStatus, Freshness, HIDE_SCOPES, Header,
    HeaderSegment, JobReply, JobRequest, JumpStep, JumpTarget, Notice, OpenTarget, Page,
    PaletteCommand, PathPart, PromptMode, PromptReply, PromptRequest, SHOW_SCOPES, ScrollPosition,
    SearchReport, ShownWatch, TOGGLE_EXECUTABLE, TOGGLE_HIDDEN, TokenInspectData,
};
use winter_model::input::CursorMove;
use winter_model::input::table::{self, KeyHelp};
use winter_model::input::{Key, KeyCode, Mods};
use winter_model::list::{ListPlace, ListView, Viewport};
use winter_model::modal::EditMode;
use winter_model::paint::{
    Caret, Frame, GutterLane, GutterMark, Icon, Point, RowWindow, Span, Style, row_height, row_text,
};
use winter_model::path::{
    abbreviate_home, normalize_path, parent_dir, path_part_label, path_parts,
};
use winter_model::vim::nav::VimNav;
use winter_vcs::watch::TreeWatch;

use entry::{Entry, EntryKind, Meta};
use listing::SortKey;
use marks::Marks;
use sizes::SharedSizes;
use source::{Listing, Opening, ReadPlan};
use tree::{Folds, Row};
use vcs::GitMarks;
use view_state::ViewState;

// ========================================================================
// Constants
// ========================================================================

/// Shown in place of the listing when a directory has nothing to show.
const EMPTY_NOTE: &str = "  (empty)";

/// What a marked row's gutter mark says, for its tooltip.
const MARKED_ABOUT: &str = "Marked, for the next operation on the marked files";

/// What the gutter's mark on a repository's directory says, for its tooltip.
const REPOSITORY_ABOUT: &str = "Git repository";

/// Shown in place of the listing while the first read of it is under way.
const READING_NOTE: &str = "  reading…";

/// What the thread reading a listing is called.
const READER_THREAD: &str = "winter dir read";

/// What leads the cursor's place among the entries in the status bar, left
/// out where the bar is short of room.
const PLACE_LABEL: &str = "Entry ";

/// How long after a failed status git is asked again, doubling with each
/// failure in a row up to the most, so git caught part-way through a
/// rebase or a checkout is read again once it is done, and one that keeps
/// failing is not asked every tick.
const GIT_RETRY: Duration = Duration::from_secs(1);
const GIT_RETRY_MOST: Duration = Duration::from_secs(30);

/// How long a key waits for the listing it asked for before the frame is
/// drawn without it. A local directory reads well inside this, so its rows
/// land with the key; a slow mount or a huge tree finishes on its own while
/// the window stays live.
#[cfg(not(test))]
const LISTING_WAIT: Duration = Duration::from_millis(40);

/// Long enough that a test's read always lands with the key that asked for
/// it, as a fast disk's does, so tests read the listing straight away.
#[cfg(test)]
const LISTING_WAIT: Duration = Duration::from_secs(10);

/// Prompt tags, one per question the listing asks.
const ASK_COPY: &str = "copy";
const ASK_MKDIR: &str = "mkdir";
const ASK_MODE: &str = "mode";
const ASK_MOVE: &str = "move";
const ASK_GIT_MOVE: &str = "git-move";
const ASK_NEW_FILE: &str = "new-file";
const ASK_RENAME: &str = "rename";
const ASK_SEARCH: &str = "search";

/// The commands the `dir` block of `keybindings.darl` can bind.
pub const COMMANDS: &[EditorCommand] = &[EditorCommand {
    label: "Toggle Edit Mode",
    name: TOGGLE_EDIT,
}];

/// The name `toggle_edit` is bound under.
const TOGGLE_EDIT: &str = "toggle_edit";

/// Directories remembered in each direction of the visit history. Matches the
/// jumplist's own depth, for the same reason: enough to walk back through a
/// session's wandering, bounded so it cannot grow without limit.
const MAX_HISTORY: usize = 100;

// ========================================================================
// Data Structures
// ========================================================================

/// A directory listing the keyboard drives: move, fold, descend, and open.
#[derive(Debug)]
pub struct DirEditor {
    /// The archivers still to run, one after another.
    archive_queue: Vec<winter_model::editor::CommandRequest>,
    /// Directories left behind, most recent last.
    back: Vec<PathBuf>,
    /// The entries a new archive is asked to be named for.
    pending_archive: Vec<PathBuf>,
    /// The names as editable text while renaming entries in place, in the
    /// manner of Emacs' `wdired`: one line per row, Vim keys over them and
    /// Emacs keys while typing, as in the editor.
    edit: Option<Rows>,
    folds: Folds,
    /// Directories stepped back out of, most recent last.
    forward: Vec<PathBuf>,
    /// When to ask git again what has changed, set by every re-read so the
    /// marks follow the listing.
    git_due: Option<Instant>,
    /// How many statuses in a row have failed, which the next retry waits
    /// longer for.
    git_failures: u32,
    /// What git says about each changed path under the listing.
    git_marks: GitMarks,
    /// The repository root git reports paths against, once it has said.
    git_top: Option<PathBuf>,
    /// Which directory shown this is, counted up as another takes its
    /// place: what git is asked carries it, so an answer about the one
    /// before is told apart.
    root_visit: u64,
    /// The repository's watch, shared with every view of it, set up off the
    /// window's thread and kept while shown: a commit, a stage, or an edit
    /// anywhere in the tree reads the marks again, not only one in a
    /// directory the listing shows.
    repo_watch: ShownWatch<TreeWatch>,
    /// Whether token and scope inspection is active over the cursor.
    inspect_scopes: bool,
    /// Whether the question being answered was asked by a choice in the
    /// actions menu, which turning it down opens again.
    actions_asked: bool,
    /// Whether the actions menu is open, its keys the next one's.
    actions_menu: bool,
    /// The entries a `v` or `V` selection covered when an operator key came
    /// over it: what the operation acts on in place of the marks and the
    /// cursor, kept while the actions menu it opened is up.
    selection: Option<Vec<PathBuf>>,
    /// Which of the actions offered the menu has selected.
    actions_selected: usize,
    /// Whether the listing about to land is of a directory just entered, so
    /// the cursor starts on its first entry, past `.` and `..`.
    landing: bool,
    /// The cursor over the rows, kept on the same entry, by its path, when
    /// the listing is read again.
    list: ListView<PathBuf>,
    /// How long a key waits for the listing it asked for (see
    /// [`LISTING_WAIT`]).
    listing_wait: Duration,
    marks: Marks,
    /// Whether the folder was not on disk when last read.
    missing: bool,
    /// The directories the other panes on screen are looking at, offered
    /// first as where a copy or a move goes.
    neighbors: Vec<PathBuf>,
    /// What the last operation reported, waiting for the status bar to take it.
    notice: Option<DirNotice>,
    /// The question asked before an action, until it is answered.
    asking: Option<DirConfirmation>,
    /// The shared Vim motion state: the `g` prefix, and the layer the
    /// listing's unclaimed keys fall through to.
    nav: VimNav,
    /// The first key of a two-key sequence, waiting for its second.
    pending: Option<Key>,
    /// The entries a question about an operation named, taken when it was
    /// asked, so the answer acts on exactly those whatever a re-read has done
    /// to the rows since.
    pending_targets: Option<Vec<PathBuf>>,
    /// The read of the listing still running, which a newer read replaces.
    reading: Option<Background<Listing>>,
    /// The files marked for the diff tool being read, which open in it once
    /// they land; what is wrong with one that cannot be read.
    comparing: Option<Background<Result<Vec<DiffText>, String>>>,
    /// A checked batch of renames waiting on the yes that runs it.
    rename_plan: Option<Vec<ops::Rename>>,
    /// A directory just opened whose children the next paint should bring
    /// into view, if they do not already fit under it. Held until the paint,
    /// since what fits is only known once the pane's height is.
    reveal: Option<PathBuf>,
    root: PathBuf,
    rows: Vec<Row>,
    /// The entry to put the cursor on once the read under way lands: one
    /// just created, or the directory just stepped out of.
    select_after_read: Option<PathBuf>,
    show_details: bool,
    show_hidden: bool,
    /// Whether directory sizes are shown, which each one has to be walked for.
    show_sizes: bool,
    /// Totals already walked, kept across reloads, root changes, and tabs
    /// since they rarely change: re-walking on every keystroke, on every step
    /// back into a directory, or in every new tab, would be the expensive
    /// mistake.
    sizes: SharedSizes,
    /// Whether a listing has landed whose directories the next tick should
    /// ask sizes for: a read lands inside whatever asked for it, which has
    /// no way to answer with a walk of its own.
    sizes_due: bool,
    /// The directory whose size walk is under way, which wears the spinner,
    /// and which keeps a listing landing mid-walk from starting a second
    /// chain beside the one its answer continues.
    sizing: Option<PathBuf>,
    sort: SortKey,
    /// When the latest size walk started: a total marked changed since then
    /// stays marked when the walk lands, since the walk may have read what
    /// the change removed.
    walk_started: Option<Instant>,
    /// The entry file work (a copy, a move, a delete, a trash) is on, which
    /// wears the spinner until the work answers.
    working_on: Option<PathBuf>,
    /// The filesystem watcher keeping this directory listing up to date,
    /// kept while shown.
    watch: ShownWatch<DirWatch>,
    /// How many columns the pane last showed, which the size and detail
    /// columns end at.
    width: usize,
}

// ========================================================================
// DirEditor
// ========================================================================

impl DirEditor {
    // --------------------------------------------------------------------
    // Reading
    // --------------------------------------------------------------------

    /// A listing of `root`, collapsed, sorted by name, hiding dotfiles.
    pub fn new(root: PathBuf) -> Self {
        let root = normalize_path(root);
        let mut editor = Self {
            back: Vec::new(),
            edit: None,
            folds: Folds::new(),
            forward: Vec::new(),
            git_due: None,
            git_failures: 0,
            git_marks: GitMarks::default(),
            git_top: None,
            root_visit: 0,
            repo_watch: ShownWatch::new(),
            inspect_scopes: false,
            actions_menu: false,
            selection: None,
            actions_asked: false,
            actions_selected: 0,
            landing: true,
            list: ListView::new(),
            listing_wait: LISTING_WAIT,
            marks: Marks::new(),
            missing: false,
            neighbors: Vec::new(),
            notice: None,
            asking: None,
            nav: VimNav::new(),
            pending: None,
            pending_targets: None,
            reading: None,
            comparing: None,
            rename_plan: None,
            archive_queue: Vec::new(),
            pending_archive: Vec::new(),
            reveal: None,
            root,
            rows: Vec::new(),
            select_after_read: None,
            show_details: false,
            show_hidden: false,
            show_sizes: false,
            sizes: SharedSizes::program(),
            sizes_due: false,
            sizing: None,
            sort: SortKey::default(),
            walk_started: None,
            working_on: None,
            watch: ShownWatch::new(),
            width: 0,
        };
        editor
            .watch
            .set(DirWatch::start(&editor.root, &editor.folds));
        editor.reload();
        editor
    }

    /// Re-read the listing, keeping the cursor on the entry it was on.
    fn reload(&mut self) {
        self.read(Opening::AsFolded);
    }

    /// Show the hidden entries, or hide them again.
    fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.reload();
    }

    /// Read the listing off the window's thread, opening what `opening`
    /// says first. The answer is waited on briefly, so a quick read lands
    /// with the key that asked for it; a slow one lands on a later tick,
    /// and the listing shows what it had meanwhile. Starting a read stops
    /// the one before it, whose answer is then never taken.
    fn read(&mut self, opening: Opening) {
        self.reading = None;
        let plan = ReadPlan {
            folds: self.folds.clone(),
            opening,
            root: self.root.clone(),
            show_hidden: self.show_hidden,
            sort: self.sort,
        };
        let work = Background::start(READER_THREAD, move |cancel| {
            source::read_listing(plan, cancel)
        });
        self.git_due = Some(Instant::now());
        match work.wait(self.listing_wait) {
            Some(listing) => self.take_listing(listing),
            None => self.reading = Some(work),
        }
    }

    /// Show what a read found.
    fn take_listing(&mut self, listing: Listing) {
        self.folds = listing.folds;
        self.missing = listing.missing;
        let listed = listing.rows.len();
        self.rows = nav_rows(&self.root);
        self.rows.extend(listing.rows);
        self.sort_by_shown_sizes();
        if let Some(watch) = self.watch.get_mut() {
            watch.sync_folds(&self.folds);
        }
        self.list
            .set_keys(self.rows.iter().map(|row| row.entry.path.clone()).collect());
        let landing = std::mem::take(&mut self.landing);
        if let Some(path) = self.select_after_read.take() {
            self.list.select(&path);
        } else if landing {
            let first = self.nav_count();
            self.list
                .set_cursor(first.min(self.rows.len().saturating_sub(1)));
        }
        self.sizes_due = self.show_sizes;
        if listing.truncated {
            self.notice = Some(DirNotice::ListedFirst(listed));
        }
    }

    /// Order the rows by the sizes they show, when sorted by size: the
    /// listing was read before its directories' totals were walked, and each
    /// total that lands may move its row. Not while names are edited, which
    /// are matched to the rows they were typed on. Whether any row moved.
    fn sort_by_shown_sizes(&mut self) -> bool {
        if self.sort != SortKey::Size || self.edit.is_some() {
            return false;
        }
        let listed = self.rows.split_off(self.nav_count().min(self.rows.len()));
        let before: Vec<PathBuf> = listed.iter().map(|row| row.entry.path.clone()).collect();
        let sorted = listing::sorted_by_size(listed, &|row| self.dir_size(row));
        let moved = sorted.iter().map(|row| &row.entry.path).ne(before.iter());
        self.rows.extend(sorted);
        moved
    }

    /// Whether a read is still running.
    fn is_reading(&self) -> bool {
        self.reading.is_some()
    }

    /// Take git's answer to one of the two refresh commands: the root, which
    /// sends for the status, or the status, which becomes the marks. A
    /// listing outside any repository has no marks. A status that fails in
    /// a repository (git part-way through a rebase or a checkout) keeps the
    /// marks and the repository's watch, and is asked for again shortly.
    fn on_git_reply(&mut self, tag: &str, succeeded: bool, stdout: &str) -> EditorOutcome {
        if !succeeded && tag == vcs::TAG_ROOT {
            self.git_marks = GitMarks::default();
            self.git_top = None;
            self.repo_watch.stop();
            return EditorOutcome::Consumed;
        }
        if !succeeded {
            let wait = GIT_RETRY
                .saturating_mul(1 << self.git_failures.min(5))
                .min(GIT_RETRY_MOST);
            self.git_failures += 1;
            self.git_due.get_or_insert(Instant::now() + wait);
            return EditorOutcome::Consumed;
        }
        if tag == vcs::TAG_ROOT {
            let Some((top, git_dir)) = vcs::parse_root(stdout) else {
                return EditorOutcome::Consumed;
            };
            self.follow_repository(&top, &git_dir);
            self.git_top = Some(top);
            return EditorOutcome::Job(JobRequest::Command(
                self.of_this_root(vcs::status_request(&self.root)),
            ));
        }
        self.git_failures = 0;
        if let Some(top) = &self.git_top {
            self.git_marks = vcs::marks(top, stdout);
        }
        EditorOutcome::Consumed
    }

    /// `request`, marked as asked about the directory shown now.
    fn of_this_root(&self, mut request: CommandRequest) -> CommandRequest {
        request.id = self.root_visit;
        request
    }

    /// Follow the repository at `top`, whose own files are in `git_dir`:
    /// set up its watch, shared with every other view of it, unless one is
    /// already followed or being set up.
    fn follow_repository(&mut self, top: &Path, git_dir: &Path) {
        let followed = self
            .repo_watch
            .get()
            .is_some_and(|watch| watch.root() == top);
        if followed || self.repo_watch.is_starting() {
            return;
        }
        self.repo_watch
            .set_starting(TreeWatch::start_in_background(top, Some(git_dir)));
    }

    /// Take the repository's watch once it is set up, and send for the marks
    /// again when it says the repository changed.
    fn look_at_repository(&mut self, now: Instant) {
        let _ = self.repo_watch.adopt();
        let changed = self
            .repo_watch
            .get_mut()
            .and_then(|watch| watch.changed(now));
        if changed.is_some() && self.git_due.is_none() {
            self.git_due = Some(now);
        }
    }

    /// The entry under the cursor: none on `.` or `..`, which are ways to
    /// go and never what an operation acts on.
    fn selected(&self) -> Option<&Row> {
        self.rows
            .get(self.list.cursor())
            .filter(|row| !row.is_nav())
    }

    /// The listed entries, without `.` and `..`.
    fn entries(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|row| !row.is_nav())
    }

    /// Whether row `index` is a directory listed, not `.` or `..`.
    fn is_listed_dir(&self, index: usize) -> bool {
        self.rows[index].entry.is_dir() && !self.rows[index].is_nav()
    }

    /// How many rows `.` and `..` take, at the top of the listing.
    fn nav_count(&self) -> usize {
        self.rows.iter().take_while(|row| row.is_nav()).count()
    }

    // --------------------------------------------------------------------
    // Moving through the tree
    // --------------------------------------------------------------------

    /// Enter what the cursor is on: a directory becomes the new root, a file is
    /// handed to the host to open. A link to a directory is entered like the
    /// directory, since that is where it leads; it is only never expanded in
    /// place, which is what keeps a tree of links from looping.
    fn enter(&mut self) -> EditorOutcome {
        match self.rows.get(self.list.cursor()).filter(|row| row.is_nav()) {
            Some(row) if row.entry.name == tree::UP => {
                self.ascend();
                return EditorOutcome::Consumed;
            }
            Some(_) => {
                self.reload();
                return EditorOutcome::Consumed;
            }
            None => {}
        }
        let Some(row) = self.selected() else {
            return EditorOutcome::Consumed;
        };
        let target = row.entry.path.clone();
        if !row.entry.is_dir() && !is_dir_through_link(&target) {
            if archive::is_browseable_archive(&target) {
                self.set_root(target);
                return EditorOutcome::Consumed;
            }
            if let Some((archive_file, rel_path)) = archive::find_archive_in_path(&target)
                && let Some(extracted) =
                    archive::extract_single_file_to_temp(&archive_file, &rel_path)
            {
                return EditorOutcome::OpenPath(OpenTarget::file(extracted));
            }
            return EditorOutcome::OpenPath(OpenTarget::file(target));
        }
        self.set_root(target);
        EditorOutcome::Consumed
    }

    /// Hand the file under the cursor to `$EDITOR`, in a pane of its own, for
    /// the editing the app's own editor deliberately cannot do.
    fn open_external(&self) -> EditorOutcome {
        match self.selected() {
            Some(row) if !row.entry.is_dir() => {
                EditorOutcome::SpawnEditor(OpenTarget::file(row.entry.path.clone()))
            }
            _ => EditorOutcome::Consumed,
        }
    }

    /// Move the listing to the parent directory, keeping the cursor on the
    /// directory just left so stepping up and down again lands where it started.
    fn ascend(&mut self) {
        let Some(parent) = parent_dir(&self.root) else {
            return;
        };
        self.select_after_read = Some(self.root.clone());
        self.set_root(parent);
    }

    fn set_root(&mut self, root: PathBuf) {
        let root = if winter_base::remote::parse(&root).is_some()
            || archive::find_archive_in_path(&root).is_some()
        {
            root
        } else {
            normalize_path(root)
        };
        if root == self.root {
            return;
        }
        self.back.push(self.root.clone());
        if self.back.len() > MAX_HISTORY {
            self.back.remove(0);
        }
        // A fresh move is a new branch of the history: what was stepped back
        // out of is no longer ahead of anywhere.
        self.forward.clear();
        self.move_root_to(root);
    }

    /// Change the root without touching the history, so a history step does not
    /// record itself.
    fn move_root_to(&mut self, root: PathBuf) {
        self.root_visit += 1;
        self.folds.retain_under(&root);
        // The visible set changes wholesale, so a mark held over would count
        // toward an operation aimed at a listing it was never part of.
        self.marks.clear();
        self.trim_sizes_around(&root);
        self.root = root;
        self.watch.set(DirWatch::start(&self.root, &self.folds));
        self.list.set_cursor(0);
        self.list.view_mut().set_scroll(0);
        self.landing = true;
        self.reload();
    }

    /// Return to the previous directory in the visit history.
    fn go_back(&mut self) {
        let Some(previous) = self.back.pop() else {
            return;
        };
        self.forward.push(self.root.clone());
        self.move_root_to(previous);
    }

    /// Undo a step taken with [`Self::go_back`].
    fn go_forward(&mut self) {
        let Some(next) = self.forward.pop() else {
            return;
        };
        self.back.push(self.root.clone());
        self.move_root_to(next);
    }

    /// The row holding the directory `index` sits inside, if any.
    fn parent_row(&self, index: usize) -> Option<usize> {
        let depth = self.rows.get(index)?.depth;
        (0..index).rev().find(|&i| self.rows[i].depth < depth)
    }

    /// The next row at the same depth, stopping at the end of the subtree the
    /// cursor is in rather than escaping into the next one.
    fn sibling_after(&self, index: usize) -> Option<usize> {
        let depth = self.rows.get(index)?.depth;
        self.rows
            .iter()
            .enumerate()
            .skip(index + 1)
            .take_while(|(_, row)| row.depth >= depth)
            .find(|(_, row)| row.depth == depth)
            .map(|(i, _)| i)
    }

    /// The previous row at the same depth, within the same subtree.
    fn sibling_before(&self, index: usize) -> Option<usize> {
        let depth = self.rows.get(index)?.depth;
        (0..index)
            .rev()
            .take_while(|&i| self.rows[i].depth >= depth)
            .find(|&i| self.rows[i].depth == depth)
    }

    /// The first row inside the expanded directory at `index`.
    fn first_child(&self, index: usize) -> Option<usize> {
        let depth = self.rows.get(index)?.depth;
        self.rows
            .get(index + 1)
            .filter(|row| row.depth == depth + 1)
            .map(|_| index + 1)
    }

    /// Put the cursor on `index`, where there is one: the shape every
    /// structural motion's answer comes in.
    fn move_to(&mut self, index: Option<usize>) {
        if let Some(index) = index {
            self.list.set_cursor(index);
        }
    }

    // --------------------------------------------------------------------
    // Folding
    // --------------------------------------------------------------------

    /// One key for stepping out: collapse an expanded directory, else move to
    /// the directory this row sits in, else leave the root itself.
    fn fold_or_step_out(&mut self) {
        let expanded = self.selected().is_some_and(|row| row.expanded);
        if expanded {
            self.toggle_fold();
            return;
        }
        match self.parent_row(self.list.cursor()) {
            Some(parent) => self.list.set_cursor(parent),
            None => self.ascend(),
        }
    }

    /// Expand every collapsed directory currently listed. Repeating it reaches
    /// one level deeper each time, so the whole tree is never read at once.
    fn expand_one_level(&mut self) {
        let collapsed: Vec<PathBuf> = self
            .entries()
            .filter(|row| row.entry.is_dir() && !row.expanded)
            .map(|row| row.entry.path.clone())
            .collect();
        if collapsed.is_empty() {
            return;
        }
        for path in collapsed {
            self.folds.expand(&path);
        }
        self.reload();
    }

    /// Collapse everything if anything is open, else open one level. One key
    /// that always does the thing the listing is not already showing.
    fn toggle_fold_all(&mut self) {
        let any_open = self.rows.iter().any(|row| row.expanded);
        if any_open {
            self.folds.collapse_all();
            self.reload();
        } else {
            self.expand_one_level();
        }
    }

    /// Expand every directory down to `depth` levels below the root, reading
    /// only as far as asked: depth 0 collapses everything. The levels are
    /// read off the window's thread, to the read's own budget.
    fn expand_to_depth(&mut self, depth: usize) {
        self.read(Opening::Depth(depth));
    }

    /// Open the whole subtree under the cursor, off the window's thread and
    /// to the read's own budget, so opening a home directory whole cannot
    /// hold the window or read without end.
    fn expand_subtree(&mut self) {
        let Some(root) = self.selected().map(|row| row.entry.path.clone()) else {
            return;
        };
        self.read(Opening::Subtree(root));
    }

    /// Close the whole subtree under the cursor, the directory included.
    fn collapse_subtree(&mut self) {
        let Some(root) = self.selected().map(|row| row.entry.path.clone()) else {
            return;
        };
        self.folds.collapse_under(&root);
        self.reload();
    }

    /// Open the subtree under the cursor, or close it when it is already open.
    fn toggle_subtree(&mut self) {
        let open = self.selected().is_some_and(|row| row.expanded);
        if open {
            self.collapse_subtree();
        } else {
            self.expand_subtree();
        }
    }

    fn toggle_fold(&mut self) {
        let Some(row) = self.selected() else {
            return;
        };
        if !row.entry.is_dir() {
            return;
        }
        let opening = !row.expanded;
        let path = row.entry.path.clone();
        self.folds.toggle(&path);
        if opening {
            self.reveal = Some(path);
        }
        self.reload();
    }

    /// Expand or collapse the directory under the cursor, whichever `expand`
    /// asks for, leaving it alone when it is already that way.
    fn expand_selected(&mut self, expand: bool) {
        let Some(row) = self.selected() else {
            return;
        };
        if !row.entry.is_dir() || row.expanded == expand {
            return;
        }
        self.toggle_fold();
    }

    // --------------------------------------------------------------------
    // Motions
    // --------------------------------------------------------------------

    /// `}`/`{`: the next or previous directory row, the listing's paragraph
    /// motion, since directories sort first and so head every group.
    fn dir_row(&mut self, forward: bool) {
        let at = self.list.cursor();
        let found = match forward {
            true => (at + 1..self.rows.len()).find(|&i| self.is_listed_dir(i)),
            false => (0..at).rev().find(|&i| self.is_listed_dir(i)),
        };
        self.move_to(found);
    }

    /// Interpret one of the shared Vim motions over the listing's rows: the
    /// paragraphs are the directory-headed groups, which is what the
    /// directories-first sort makes of the rows. The motions along a row are
    /// the window's column cursor's.
    fn apply_motion(&mut self, motion: CursorMove) {
        if self.list.apply_motion(motion) {
            return;
        }
        match motion {
            CursorMove::ParagraphForward => self.dir_row(true),
            CursorMove::ParagraphBack => self.dir_row(false),
            _ => {}
        }
    }

    // --------------------------------------------------------------------
    // Search and marks
    // --------------------------------------------------------------------

    /// The names a search reads over, one per row.
    fn names(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.entry.name.clone()).collect()
    }

    /// Remember `query` and move to the first entry whose name holds it.
    fn search_for(&mut self, query: &str) -> EditorOutcome {
        let names = self.names();
        if let Some(miss) = self.list.search_for(&names, query) {
            self.notice = Some(DirNotice::Search(miss));
        }
        EditorOutcome::Consumed
    }

    /// Move to the next entry matching the last search, or report that there is
    /// nothing to move to: a listing that silently stays put looks broken.
    fn search_step(&mut self, forward: bool) -> EditorOutcome {
        let names = self.names();
        if let Some(miss) = self.list.search_step(&names, forward) {
            self.notice = Some(DirNotice::Search(miss));
        }
        EditorOutcome::Consumed
    }

    fn toggle_mark(&mut self) {
        let Some(row) = self.selected() else {
            return;
        };
        let path = row.entry.path.clone();
        self.marks.toggle(&path);
        self.list.step_rows(1);
    }

    fn unmark_selected(&mut self) {
        let Some(row) = self.selected() else {
            return;
        };
        let path = row.entry.path.clone();
        self.marks.remove(&path);
        self.list.step_rows(1);
    }

    fn mark_all(&mut self) {
        let listed: Vec<PathBuf> = self.entries().map(|r| r.entry.path.clone()).collect();
        for path in listed {
            self.marks.insert(&path);
        }
    }

    /// The paths the next operation acts on: the entries a selection covers
    /// when an operator came over one, else every mark still listed, or the
    /// entry under the cursor when nothing is marked.
    fn targets(&self) -> Vec<PathBuf> {
        if let Some(selection) = &self.selection {
            return selection.clone();
        }
        let listed: Vec<PathBuf> = self.entries().map(|r| r.entry.path.clone()).collect();
        let cursor = self.selected().map(|row| row.entry.path.as_path());
        marks::targets(&self.marks, &listed, cursor)
    }

    // --------------------------------------------------------------------
    // Questions
    // --------------------------------------------------------------------

    /// Ask a question, carrying the tag that says what the answer is for.
    /// Ask `asked` before the action it is about, which `on_confirm` takes
    /// once the user says yes.
    fn confirm(&mut self, asked: DirConfirmation) -> EditorOutcome {
        let confirmation = asked.to_confirmation();
        self.asking = Some(asked);
        EditorOutcome::Confirm(confirmation)
    }

    fn ask(&self, tag: &'static str, label: String, initial: String) -> EditorOutcome {
        EditorOutcome::Prompt(PromptRequest {
            initial,
            label,
            mode: PromptMode::Text,
            tag,
        })
    }

    /// Ask what name to move to, highlighting what it matches as it is typed.
    fn ask_search(&self) -> EditorOutcome {
        EditorOutcome::Prompt(PromptRequest::search(ASK_SEARCH))
    }

    // --------------------------------------------------------------------
    // Painting
    // --------------------------------------------------------------------

    /// The row `index` paints as, the icon beside it, and its gutter marks.
    fn paint_row(
        &self,
        index: usize,
        now: SystemTime,
    ) -> (Vec<Span>, Vec<Icon>, Vec<Option<GutterMark>>) {
        let row = &self.rows[index];
        let edited = self.edited_name(index, row);
        rows::entry_row(
            row,
            edited.as_ref(),
            rows::RowStyle {
                marked: self.marks.contains(&row.entry.path),
                show_details: self.show_details,
                show_sizes: self.show_sizes,
                size: self.dir_size(row),
                walking: self.is_walking(row),
                working: self.working_on.as_ref() == Some(&row.entry.path),
                width: self.width,
                git: self.git_marks.get(&row.entry.path),
            },
            now,
        )
    }
}

impl DirEditor {
    /// The diff of the files marked for it, once they have been read:
    /// `None` while they are still being read, or when none are.
    fn take_compared(&mut self) -> Option<EditorOutcome> {
        let read = self.comparing.take_if(|read| read.is_done())?;
        Some(match read.poll() {
            Some(Ok(texts)) => EditorOutcome::Diff(DiffRequest {
                ancestor: None,
                merge: None,
                texts,
            }),
            Some(Err(why)) => {
                self.notice = Some(DirNotice::Unreadable(why));
                EditorOutcome::Consumed
            }
            None => EditorOutcome::Consumed,
        })
    }
}

impl Page for DirEditor {
    fn read_again(&mut self) -> Option<EditorOutcome> {
        self.on_act(keys::Act::Reload)
    }

    /// Over the listing's rows; a rename or a new name being typed keeps
    /// the key for its field.
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        if self.edit.is_some() {
            return EditorOutcome::Ignored;
        }
        self.apply_motion(nav.motion());
        EditorOutcome::Consumed
    }

    /// Shown, the listing watches its folders again, and reads what
    /// changed while out of sight: a folder moved in from a terminal, or a
    /// commit that changes the marks, which follow the repository anew.
    fn on_shown(&mut self) -> EditorOutcome {
        let (root, folds) = (&self.root, &self.folds);
        if self.watch.show(|| DirWatch::start(root, folds)) == Freshness::Stale {
            self.reload();
        }
        if self.repo_watch.show_starting(|| None) == Freshness::Stale {
            self.git_due = Some(Instant::now());
        }
        EditorOutcome::Consumed
    }

    /// Not shown, it lets its watches go.
    fn on_hidden(&mut self) {
        self.watch.hide();
        self.repo_watch.hide();
    }

    fn picks_rows(&self) -> bool {
        true
    }

    fn set_neighbors(&mut self, dirs: Vec<PathBuf>) {
        self.neighbors = dirs;
        self.neighbors.retain(|dir| *dir != self.root);
    }

    fn next_tick(&self) -> Option<Instant> {
        // A read wakes the window as it lands, and is taken then, unless
        // names are being edited, which hold it back. Sizes for a listing
        // just landed are asked for on the very next tick.
        let landed = self.edit.is_none()
            && self
                .reading
                .as_ref()
                .is_some_and(|reading| reading.is_done());
        let read = (self.sizes_due || landed).then(Instant::now);
        // A change that waits for the names being edited, or for the read on
        // its way, names no moment: it is past due already, and the loop
        // would go round without a rest until it could be read.
        let holds_reloads = self.edit.is_some() || self.reading.is_some();
        let watch = self
            .watch
            .get()
            .and_then(|watch| watch.next_look(Instant::now(), holds_reloads));
        // Files read for the diff tool wake the window as they land.
        let compared = self
            .comparing
            .as_ref()
            .and_then(|read| read.is_done().then(Instant::now));
        // The repository's watch wakes the window when it has news, and
        // its setting up when it is done.
        let now = Instant::now();
        let repository = self.repo_watch.next_look(now, |watch| watch.next_look(now));
        [self.git_due, read, watch, compared, repository]
            .into_iter()
            .flatten()
            .min()
    }

    fn on_tick(&mut self, now: Instant) -> EditorOutcome {
        if let Some(compared) = self.take_compared() {
            return compared;
        }
        // While names are being edited, a read that lands waits: the edits
        // are matched to the rows they were typed on, and new rows under them
        // would rename other files.
        let landed = match self.edit {
            Some(_) => None,
            None => self.reading.as_ref().and_then(Background::poll),
        };
        if let Some(listing) = landed {
            self.reading = None;
            self.take_listing(listing);
        }
        let reload_due = self.watch.get_mut().is_some_and(|watch| {
            if watch.changed(now) {
                if self.reading.is_some() || self.edit.is_some() {
                    watch.defer();
                    false
                } else {
                    true
                }
            } else {
                false
            }
        });
        if reload_due {
            self.reload();
        }
        // The sizes over what changed are walked again only once the changes
        // stop, so a busy directory is not walked on every save.
        let settled = self
            .watch
            .get_mut()
            .map(|watch| watch.settled(now))
            .unwrap_or_default();
        if !settled.is_empty() {
            self.mark_sizes_changed(&settled);
        }
        self.look_at_repository(now);
        match self.git_due.filter(|due| *due <= now) {
            Some(_) => {
                self.git_due = None;
                EditorOutcome::Job(JobRequest::Command(
                    self.of_this_root(vcs::root_request(&self.root)),
                ))
            }
            // Git goes first; the sizes wait for the tick after it.
            None if self.sizes_due => {
                self.sizes_due = false;
                self.request_next_size()
            }
            None => EditorOutcome::Consumed,
        }
    }

    fn on_window_focus(&mut self) {
        // Another app may have run git while Winter was away: the marks are
        // read again, whatever the watch said or missed.
        self.git_due = Some(Instant::now());
    }

    fn on_resume(&mut self) -> EditorOutcome {
        // A file edited under the listing has a new size and a new mtime, and
        // a file created or deleted is a row that is not there. Not while
        // names are being edited, though: that would move the rows they were
        // typed on.
        if self.edit.is_none() {
            self.reload();
        }
        EditorOutcome::Consumed
    }

    fn paths_changed(&mut self, paths: &[PathBuf]) {
        // The totals over what Winter just deleted, moved, or copied are
        // walked again now, rather than once a watch has settled, which
        // never sees inside a folder shown closed.
        self.mark_sizes_changed(paths);
    }

    fn on_job(&mut self, reply: JobReply) -> EditorOutcome {
        match reply {
            JobReply::Command(out) if out.tag == archive::TAG_ARCHIVE => {
                return self.archive_done(&out);
            }
            JobReply::Command(out) if out.tag == vcs::TAG_ACTION => {
                self.notice = Some(match out.succeeded() {
                    true => DirNotice::GitDone,
                    false => DirNotice::GitFailed(out.failure_detail()),
                });
                self.marks.clear();
                self.reload();
                return EditorOutcome::Consumed;
            }
            JobReply::Command(out) => {
                // Asked of the directory shown before: its answer would mark
                // this one's rows by another repository.
                if out.id != self.root_visit {
                    return EditorOutcome::Consumed;
                }
                return self.on_git_reply(out.tag, out.succeeded(), &out.stdout);
            }
            // A listing asks for no searches or process lists of its own.
            JobReply::Files(_)
            | JobReply::Processes(_)
            | JobReply::Monitor(_)
            | JobReply::Search(_)
            | JobReply::System(_) => return EditorOutcome::Consumed,
            JobReply::DirSize { bytes, inner, path } => {
                self.sizing = None;
                self.record_sizes(path, bytes, inner);
                if self.sort_by_shown_sizes() {
                    self.list
                        .set_keys(self.rows.iter().map(|row| row.entry.path.clone()).collect());
                }
            }
            JobReply::FileOpsStep(step) => {
                self.working_on = Some(step.at);
                return EditorOutcome::Consumed;
            }
            JobReply::FileOps(result) => {
                self.working_on = None;
                self.notice = Some(match result {
                    Ok(report) => DirNotice::Done(report),
                    Err(report) => DirNotice::Failed(report),
                });
                self.marks.clear();
                self.reload();
                return EditorOutcome::Consumed;
            }
        }
        self.request_next_size()
    }

    fn on_confirm(&mut self, yes: bool) -> EditorOutcome {
        self.list.view_mut().release();
        let asked_by_menu = std::mem::take(&mut self.actions_asked);
        let Some(asked) = self.asking.take() else {
            return EditorOutcome::Consumed;
        };
        match (asked, yes) {
            (DirConfirmation::Delete(_), true) => return self.remove_targets(true),
            (DirConfirmation::Trash(_), true) => return self.remove_targets(false),
            (DirConfirmation::RenameEntries { .. }, true) => {
                return match self.rename_plan.take() {
                    Some(plan) => self.run_renames(plan),
                    None => EditorOutcome::Consumed,
                };
            }
            // A batch turned down stays on screen to be fixed or applied.
            (DirConfirmation::RenameEntries { .. }, false) => {
                self.rename_plan = None;
                self.notice = Some(DirNotice::StillEditing);
            }
            // Turned down, a question the actions menu asked goes back to
            // the menu, as `Esc` in a submenu goes back to its parent.
            (DirConfirmation::Delete(_) | DirConfirmation::Trash(_), false) => {
                self.pending_targets = None;
                match asked_by_menu {
                    true => self.actions_menu = true,
                    false => self.notice = Some(DirNotice::Cancelled),
                }
            }
        }
        EditorOutcome::Consumed
    }

    fn on_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        self.list.view_mut().release();
        let asked_by_menu = std::mem::take(&mut self.actions_asked);
        match reply.answer {
            // A search moves the cursor and nothing else, so it must not clear
            // the marks or re-read the listing the way an operation does.
            Some(answer) if reply.tag == ASK_SEARCH => return self.search_for(&answer),
            Some(answer) if reply.tag == archive::ASK_COMPRESS => return self.compress_to(&answer),
            Some(answer) => return self.apply_answer(reply.tag, &answer),
            // Turned down, a question the actions menu asked goes back to
            // the menu, as `Esc` in a submenu goes back to its parent.
            None if asked_by_menu => {
                self.pending_targets = None;
                self.actions_menu = true;
            }
            None => {
                self.pending_targets = None;
                self.notice = Some(DirNotice::Cancelled);
            }
        }
        EditorOutcome::Consumed
    }

    fn on_prompt_input(&mut self, query: &str, tag: &'static str) -> EditorOutcome {
        if tag == ASK_SEARCH && !query.is_empty() {
            self.search_for(query)
        } else {
            EditorOutcome::Ignored
        }
    }

    /// While the names are edited, the caret in the name under the cursor,
    /// a block in Normal mode and the typing shape while typing, drawn by the
    /// window as in every other editor; else none, the row its own cursor.
    fn caret(&self) -> Option<Caret> {
        let edit = self.edit.as_ref()?;
        let row = self.rows.get(self.list.cursor())?;
        Some(Caret {
            col: rows::name_col(row) + edit.col(),
            insert: edit.is_typing(),
        })
    }

    fn title(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.root.to_string_lossy().to_string())
    }

    /// Clipboard text goes into the name being edited, and nowhere else.
    fn on_paste(&mut self, text: String) -> EditorOutcome {
        if let Some(edit) = self.edit.as_mut() {
            edit.paste(&text);
        }
        EditorOutcome::Consumed
    }

    fn visit_viewports(&mut self, visit: &mut dyn FnMut(&mut Viewport)) {
        visit(self.list.view_mut());
    }

    fn on_scroll(&mut self, lines: isize) -> EditorOutcome {
        // The view moves and the cursor stays, as in an editor.
        self.list.view_mut().wheel(lines);
        EditorOutcome::Consumed
    }

    fn scroll_position(&self) -> Option<ScrollPosition> {
        self.list.scroll_position()
    }

    fn scroll_to(&mut self, offset: usize) -> EditorOutcome {
        self.list.scroll_to(offset);
        EditorOutcome::Consumed
    }

    fn on_mouse(&mut self, at: Point) -> EditorOutcome {
        if at.drag || self.edit.is_some() {
            return EditorOutcome::Ignored;
        }
        self.list.view_mut().release();
        let index = self.list.view().scroll() + at.row;
        if index >= self.rows.len() {
            return EditorOutcome::Ignored;
        }
        let row = &self.rows[index];
        if row.entry.is_dir() && at.col < row.depth * 2 + 2 {
            self.list.set_cursor(index);
            self.toggle_fold();
            return EditorOutcome::Consumed;
        }
        self.list.set_cursor(index);
        EditorOutcome::Consumed
    }

    /// Whether the row is marked, which its band shows by color alone,
    /// whether it holds a repository, and its git state.
    fn gutter_tooltip(&self, row: usize) -> Option<String> {
        let index = self.list.view().scroll() + row;
        let shown = self.rows.get(index)?;
        if self
            .edited_name(index, shown)
            .is_some_and(|edited| edited.changed)
        {
            return Some(format!("Renamed from {}, not saved yet", shown.entry.name));
        }
        let git = self
            .git_marks
            .get(&shown.entry.path)
            .map(|status| status.name());
        let marked = self
            .marks
            .contains(&shown.entry.path)
            .then_some(MARKED_ABOUT);
        let repository = shown.entry.is_repository.then_some(REPOSITORY_ABOUT);
        let said: Vec<&str> = [marked, repository, git].into_iter().flatten().collect();
        (!said.is_empty()).then(|| said.join(". "))
    }

    fn on_double_click(&mut self, at: Point) -> EditorOutcome {
        if self.edit.is_some() {
            return EditorOutcome::Ignored;
        }
        let index = self.list.view().scroll() + at.row;
        if index >= self.rows.len() {
            return EditorOutcome::Ignored;
        }
        let row = &self.rows[index];
        if row.entry.is_dir() && at.col < row.depth * 2 + 2 {
            return EditorOutcome::Consumed;
        }
        self.list.set_cursor(index);
        self.enter()
    }

    /// The path to the listed folder, and the names of the columns over the
    /// listing.
    fn header(&self) -> Header {
        let path = path_parts(&self.root)
            .iter()
            .map(|dir| PathPart::new(path_part_label(dir)))
            .collect();
        let columns = rows::column_names(rows::HeaderFlags {
            show_details: self.show_details,
            show_sizes: self.show_sizes,
            sort: self.sort,
            width: self.width,
        });
        Header::new(vec![
            HeaderSegment::Path(path),
            HeaderSegment::Columns(columns),
        ])
    }

    /// A press on a column's name: Size or Age sorts by it, or by name
    /// again when the listing is sorted by it already.
    fn on_header_part(&mut self, action: u16) -> EditorOutcome {
        let by = match action {
            rows::SORT_SIZE_ACTION => SortKey::Size,
            rows::SORT_AGE_ACTION => SortKey::Modified,
            _ => return EditorOutcome::Ignored,
        };
        self.sort = match self.sort == by {
            true => SortKey::Name,
            false => by,
        };
        self.reload();
        EditorOutcome::Consumed
    }

    fn on_path_part(&mut self, index: usize) -> EditorOutcome {
        let dirs = path_parts(&self.root);
        let Some(dir) = dirs.get(index) else {
            return EditorOutcome::Ignored;
        };
        // The folder the listing came up from is the one selected in it.
        self.select_after_read = dirs.get(index + 1).cloned();
        self.set_root(dir.clone());
        EditorOutcome::Consumed
    }

    /// One icon lane, always: a row's mark for an operation, else its git
    /// state. Kept whether or not anything is marked or changed, so the
    /// listing's text never moves when the first mark arrives.
    fn gutter_lanes(&self) -> Vec<GutterLane> {
        vec![GutterLane::Icon]
    }

    fn content(&mut self, rows: usize, cols: usize, wrap: bool) -> Frame {
        let now = SystemTime::now();
        self.width = cols;
        let visible = rows;
        // Remember the viewport for the half-page motions, which key handling
        // needs between paints.
        self.list.view_mut().set_rows(visible);
        let mut frame_rows = Vec::new();
        if self.rows.is_empty() {
            let note = match self.is_reading() {
                true => READING_NOTE,
                false => EMPTY_NOTE,
            };
            frame_rows.push(vec![Span::new(Style::Dim, note)]);
            return Frame::new(frame_rows);
        }
        let reveal = self
            .reveal
            .take()
            .and_then(|path| self.list.position(&path));
        // An entry's height, measured on demand: the wrapping window walks
        // only the rows it may paint, so a listing longer than the pane is not
        // painted in full to measure it. The cursor is taken out for the
        // layout, which reads every other part of the listing.
        let mut list = std::mem::take(&mut self.list);
        let height =
            |index: usize| row_height(&row_text(&self.paint_row(index, now).0), cols, wrap, 0);
        let mut placed = list.place(visible, height);
        if let Some(start) = reveal_start(&self.rows, &placed.window, reveal) {
            list.view_mut().set_scroll(start);
            placed = list.place(visible, height);
        }
        self.list = list;
        let window = placed.window;
        let mut icons: Vec<Icon> = Vec::new();
        let mut gutter = Vec::new();
        for index in (window.start..self.rows.len()).take(window.count) {
            let (spans, row_icons, marks) = self.paint_row(index, now);
            let row = frame_rows.len();
            icons.extend(row_icons.into_iter().map(|icon| Icon { row, ..icon }));
            frame_rows.push(spans);
            gutter.push(marks);
        }
        let frame = Frame::new(frame_rows).with_icons(icons).with_gutter(gutter);
        placed.apply(frame, 0)
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take().map(DirNotice::into_notice)
    }

    fn shown_search(&self) -> Option<SearchReport> {
        self.list.shown_search()
    }

    fn end_search(&mut self) {
        self.list.end_search();
    }

    /// The edit mode: Normal when browsing or editing in Normal mode, Insert
    /// while typing a rename, the current item index out of total items, and
    /// how much is marked for the next operation.
    fn status(&self) -> EditorStatus {
        // Counted among the entries; on `.` or `..`, none of them.
        let total = self.rows.len() - self.nav_count();
        let at = self.list.cursor().checked_sub(self.nav_count());
        let item_pos = match (total, at) {
            (0, _) | (_, None) => format!("{PLACE_LABEL}0/{total}"),
            (_, Some(at)) => format!("{PLACE_LABEL}{}/{total}", at + 1),
        };
        let marked = self.marks.len();
        let mode = self
            .edit
            .as_ref()
            .map_or(EditMode::Normal, |edit| edit.mode());
        let mut segments = vec![item_pos];
        if marked > 0 {
            segments.push(format!("{marked} marked"));
        }
        EditorStatus {
            mode: Some(mode),
            segments,
        }
    }

    fn status_short(&self, segment: &str) -> Option<String> {
        segment.strip_prefix(PLACE_LABEL).map(str::to_string)
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        // A key of its own means the menu's question, if any, is behind us.
        self.actions_asked = false;
        if self.inspect_scopes && key.chord() == (Mods::NONE, KeyCode::Escape) {
            self.inspect_scopes = false;
            return EditorOutcome::Consumed;
        }
        if self.actions_menu {
            return self.actions_key(key);
        }
        self.dispatch_key(key)
    }

    fn action_menu(&self) -> Option<winter_model::view::ActionMenuView> {
        self.actions_action_menu()
    }

    fn select_action_menu_row(&mut self, row: usize) {
        if self.actions_menu {
            self.actions_selected = row;
        }
    }

    fn run_command(&mut self, name: &str) -> Option<EditorOutcome> {
        match name {
            SHOW_SCOPES => {
                self.inspect_scopes = !self.inspect_scopes;
                Some(EditorOutcome::Consumed)
            }
            HIDE_SCOPES => {
                self.inspect_scopes = false;
                Some(EditorOutcome::Consumed)
            }
            TOGGLE_EDIT => Some(self.toggle_edit()),
            TOGGLE_EXECUTABLE => Some(self.toggle_executable()),
            TOGGLE_HIDDEN => {
                self.toggle_hidden();
                Some(EditorOutcome::Consumed)
            }
            ARCHIVE_EXTRACT => Some(self.toggle_archive()),
            ARCHIVE_COMPRESS => Some(self.ask_compress()),
            _ => self.run_entry(name),
        }
    }

    fn palette_commands(&self) -> Vec<PaletteCommand> {
        self.palette()
    }

    /// An operator key over a `v` or `V` selection acts on every entry the
    /// selection covers, `.` and `..` left out.
    fn on_selected_rows_key(
        &mut self,
        key: &Key,
        rows: RangeInclusive<usize>,
    ) -> Option<EditorOutcome> {
        if self.edit.is_some() || self.actions_menu {
            return None;
        }
        let act = table::find(&keys::KEYS, key)?;
        let scroll = self.list.view().scroll();
        let paths: Vec<PathBuf> = self
            .rows
            .iter()
            .skip(scroll + rows.start())
            .take(rows.end() - rows.start() + 1)
            .filter(|row| !row.is_nav())
            .map(|row| row.entry.path.clone())
            .collect();
        if paths.is_empty() {
            return None;
        }
        self.act_on_selection(act, paths)
    }

    fn context_items(&self) -> Vec<EditorMenuItem> {
        self.menu_items()
    }

    fn keys(&self) -> Vec<KeyHelp> {
        self.key_help()
    }

    fn jump_targets(&self) -> Option<Vec<JumpTarget>> {
        // The entries, by their rows: `.` and `..` are a key away already.
        let targets = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.is_nav())
            .map(|(idx, row)| {
                let name = self
                    .edited_name(idx, row)
                    .map(|e| e.text)
                    .unwrap_or_else(|| row.entry.name.clone());
                let label = format!("{:>5}  {}{}", idx + 1, "  ".repeat(row.depth), name);
                JumpTarget::new(idx, label).with_icon(rows::icon_kind(row))
            })
            .collect();
        Some(targets)
    }

    fn jump_cursor(&self) -> Option<usize> {
        Some(self.list.cursor())
    }

    fn on_jump(&mut self, step: JumpStep) {
        self.list.on_jump(step);
    }

    fn token_inspect(&mut self) -> Option<TokenInspectData> {
        let cursor = self.list.cursor();
        self.token_inspect_at(cursor, 0)
    }

    fn token_inspect_at(&mut self, _row: usize, col: usize) -> Option<TokenInspectData> {
        if !self.inspect_scopes {
            return None;
        }
        let cursor = self.list.cursor();
        let (character, position, scopes, color_rule, style) =
            if let Some(row) = self.rows.get(cursor) {
                let name = &row.entry.name;
                let ch = name
                    .chars()
                    .nth(col)
                    .unwrap_or_else(|| name.chars().next().unwrap_or(' '));
                let character = TokenInspectData::format_char(ch);
                let position = TokenInspectData::format_position(cursor, col);
                let mut scopes = vec!["source.dir".to_string()];
                let (color_rule, style) = match row.entry.kind {
                    entry::EntryKind::Dir => {
                        scopes.push("entity.name.directory".to_string());
                        (Some("header_accent".to_string()), Some("bold".to_string()))
                    }
                    entry::EntryKind::File => {
                        scopes.push("entity.name.file".to_string());
                        let mark = self.git_marks.get(&row.entry.path);
                        if let Some(mark) = mark {
                            scopes.push(format!("git.status.{:?}", mark).to_lowercase());
                            (Some("git.status".to_string()), None)
                        } else {
                            (Some("normal".to_string()), None)
                        }
                    }
                    entry::EntryKind::Symlink => {
                        scopes.push("entity.name.symlink".to_string());
                        (Some("link".to_string()), None)
                    }
                };
                (character, position, scopes, color_rule, style)
            } else {
                (
                    "' ' (U+0020)".to_string(),
                    TokenInspectData::format_position(cursor, col),
                    vec!["source.dir".to_string()],
                    Some("dim".to_string()),
                    None,
                )
            };
        Some(TokenInspectData {
            character,
            color_rule,
            foreground_hex: None,
            language: "Directory".to_string(),
            position,
            scopes,
            style,
        })
    }

    /// The directory listed, wherever the cursor is: a terminal, a split,
    /// or the file browser opened from here starts where the user is
    /// looking, not in a folder the tree happens to have open.
    fn cwd(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    fn cursor_entry(&self) -> Option<PathBuf> {
        let row = self.selected().filter(|row| !row.is_nav())?;
        Some(row.entry.path.clone())
    }
}

impl Editor for DirEditor {
    fn save_view(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(self.list.saved_place()))
    }

    fn restore_view(&mut self, state: Box<dyn std::any::Any>) {
        if let Ok(place) = state.downcast::<ListPlace<PathBuf>>() {
            self.list.restore_place(*place);
        }
    }

    fn snapshot(&self) -> Option<OpenTarget> {
        Some(OpenTarget::file(self.root.clone()))
    }

    fn session_state(&self) -> Option<String> {
        ViewState {
            show_details: self.show_details,
            show_hidden: self.show_hidden,
            show_sizes: self.show_sizes,
            sort: self.sort,
        }
        .to_words()
    }

    /// The listing read when the tab was made is read again only when it
    /// lists other entries or orders them otherwise; sizes are asked for on
    /// the next tick.
    fn restore_session_state(&mut self, state: &str) {
        let state = ViewState::from_words(state);
        let relist = state.show_hidden != self.show_hidden || state.sort != self.sort;
        self.show_details = state.show_details;
        self.show_hidden = state.show_hidden;
        self.sort = state.sort;
        if state.show_sizes && !self.show_sizes {
            self.show_sizes = true;
            self.sizes.read_kept();
            self.sizes_due = true;
        }
        if relist {
            self.reload();
        }
    }

    fn root_dir(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    /// The folder was not there when last read.
    fn is_missing_on_disk(&self) -> bool {
        self.missing
    }

    /// The folder listed, when it is one on this machine: a folder inside an
    /// archive is never on disk itself.
    fn presence_path(&self) -> Option<PathBuf> {
        let local = winter_base::remote::remote_of(&self.root).is_none()
            && archive::find_archive_in_path(&self.root).is_none();
        local.then(|| self.root.clone())
    }

    fn set_missing_on_disk(&mut self, missing: bool) {
        self.missing = missing;
    }

    fn address(&self) -> Option<String> {
        Some(abbreviate_home(&self.root))
    }

    /// Every marked entry's path, one per line; with nothing marked, the
    /// directory the cursor's entry sits in, which is the listing's own unless
    /// the cursor is inside a folder expanded beneath it.
    fn file_reference(&self) -> Option<String> {
        let listed: Vec<PathBuf> = self.entries().map(|r| r.entry.path.clone()).collect();
        let marked = self.marks.in_order(&listed);
        if marked.is_empty() {
            let dir = self
                .selected()
                .and_then(|row| row.entry.path.parent())
                .unwrap_or(&self.root);
            return Some(abbreviate_home(dir));
        }
        let refs: Vec<String> = marked.iter().map(|p| abbreviate_home(p)).collect();
        Some(refs.join("\n"))
    }
}

// ========================================================================
// Helpers
// ========================================================================

/// Where to scroll so a just-opened directory shows what it opened: the row
/// itself, once the rows nested under it run past the window's bottom, since
/// from there the most of them fit. `None` leaves the window alone, which is
/// the case whenever they already show in full and whenever nothing was
/// opened at all.
fn reveal_start(rows: &[Row], window: &RowWindow, at: Option<usize>) -> Option<usize> {
    let at = at?;
    let head = rows.get(at)?;
    let end = rows
        .iter()
        .enumerate()
        .skip(at + 1)
        .take_while(|(_, row)| row.depth > head.depth)
        .map(|(index, _)| index)
        .last()
        .unwrap_or(at);
    (end >= window.start + window.count).then_some(at)
}

/// Whether `path` is a link that leads to a directory.
fn is_dir_through_link(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// The final component of `path`, as text.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// The rows leading to `root` itself and, where it has one, its parent,
/// listed first.
fn nav_rows(root: &Path) -> Vec<Row> {
    let here = Entry::new(
        EntryKind::Dir,
        Meta::default(),
        tree::HERE.to_string(),
        root.to_path_buf(),
    );
    let up = parent_dir(root).map(|parent| {
        Entry::new(
            EntryKind::Dir,
            Meta::default(),
            tree::UP.to_string(),
            parent,
        )
    });
    std::iter::once(here)
        .chain(up)
        .map(|entry| Row::new(0, entry, false))
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests;

//! Editor tabs: what kind each is, and opening one beside the focused tab.
//! The rest of an editor tab's life lives in the submodules:
//!
//! - [`closing`]: asking before closing what would be lost, and closing.
//! - [`compile`]: builds run in a Compile tab, and the LaTeX ones a save starts.
//! - [`buffers`]: the editors open apart from the tabs showing them, the
//!   buried ones, and reopening a closed tab.
//! - [`prompt`]: questions an editor asks, and the answers typed or picked.
//! - [`keys`]: keys, clicks, and scrolls offered to the editor, and its answers.
//! - [`cursor`]: a Vim-style text cursor over an editor's rows.
//! - [`open_with`]: the focused tab's file, opened in another editor.
//! - [`remote`]: the file browser as root, in a container, or over SSH.

pub(in crate::window) mod buffers;
pub(crate) mod closing;
pub(in crate::window) mod column;
pub(in crate::window) mod compile;
pub(crate) mod cursor;
pub(in crate::window) mod extension_inline;
pub(in crate::window) mod extension_servers;
pub(crate) mod keys;
pub(in crate::window) mod lsp;
pub(in crate::window) mod notice;
pub(crate) mod open_with;
pub(in crate::window) mod presence;
pub(in crate::window) mod problems;
pub(crate) mod prompt;
mod rebind;
pub(crate) mod remote;
pub(in crate::window) mod send;
pub(in crate::window) mod tab_keys;

use std::path::PathBuf;
use std::time::Instant;

use crate::config::{Config, Placement};
use crate::control::AgentState;
use crate::editors::hex::HexEditor;
use crate::editors::image::ImageEditor;
use crate::editors::keys::KeysEditor;
use crate::editors::launcher::LauncherEditor;
use crate::editors::list::ListEditor;
use crate::editors::notifications::NotificationsEditor;
use crate::editors::preview::PreviewEditor;
use crate::editors::settings::SettingsEditor;
use crate::editors::todo::TodoPage;
use crate::session::EditorSession;
use winter_base::edit_wait::EditWaiter;
use winter_base::project;
use winter_dir::DirEditor;
use winter_git::GitEditor;
use winter_model::editor::{
    CompareRequest, Editor, GitViewRequest, Notice, OpenTarget, Page, PdfMark,
};
use winter_model::guard::Guarded;
use winter_model::layout::{Direction, Layout, TabId};
use winter_monitor::ports::PortsEditor;
use winter_monitor::proc::ProcEditor;
use winter_monitor::startup::StartupEditor;
use winter_monitor::sys::SysEditor;
use winter_pdf::PdfEditor;
use winter_terminal::session::git_editor_command;
use winter_text::TextEditor;

pub(in crate::window) use self::closing::{Closing, PendingClose};
pub(in crate::window) use self::prompt::{ActivePick, ActivePrompt};

use super::agents::AgentsPage;
use super::commands::window_commands;
use super::notices::now_seconds;
use super::panels::ViewKind;
use super::{App, SPLIT_RATIO};
use crate::window::editor::buffers::{BufferId, Owner};
use crate::window::editor::notice::HostNotice;
use buffers::PageRef;

// ========================================================================
// Constants
// ========================================================================

/// The scratch file's name, beside the settings.
const SCRATCH_FILE: &str = "scratch.md";

// ========================================================================
// Data Structures
// ========================================================================

/// Which kind of editor a tab holds: a peer of the terminal, opened by its own
/// chord.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum EditorKind {
    /// The managed agents of a repository, a page of their own.
    Agents,
    /// A build, its output, and the places it points at.
    Compile,
    Dir,
    /// Texts compared and merged region by region.
    Diff,
    /// An extension's view, by its kind's full id.
    Extension(&'static str),
    /// The extensions installed as files, and what each may reach.
    Extensions,
    Git,
    /// A file's bytes.
    Hex,
    Image,
    Keys,
    /// What a split opens: the place held for a terminal, a file, a
    /// listing, or the git view.
    Launcher,
    /// A picker's rows, saved as a buffer of their own.
    List,
    Notifications,
    Pdf,
    /// Every socket and the process holding it.
    Ports,
    /// A Markdown document as it reads rendered.
    Preview,
    Proc,
    /// Every setting of Winter's and its extensions', a page of its own.
    Settings,
    /// What starts on its own at boot or login.
    Startup,
    Sys,
    /// The text editor, which edits a file's text.
    Text,
    /// The comments holding a todo keyword (`TODO`, `FIXME`) across a
    /// project, a page of their own.
    Todo,
    /// A panel's view, held in no pane.
    View(ViewKind),
}

/// Where a tab a tool opens goes, once [`App::spot_for`] has focused its
/// pane.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Spot {
    /// The focused pane, right after the tab it shows.
    Focused,
    /// A pane split off to the focused one's right.
    Split,
}

/// How well a pane takes a tab read beside the work, the fittest first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Fit {
    /// It shows the same tool.
    SameTool,
    /// It shows a page or an editor.
    Tool,
    /// It shows a terminal at its prompt.
    Prompt,
    /// It shows an agent or a program at work, which goes on behind the
    /// tab opened over it.
    Busy,
}

/// What the window knows of one built-in kind of editor besides its
/// variant: what it is called, and how it opens.
struct KindInfo {
    /// Whether a buried buffer of the kind comes back with the session.
    kept_buried: bool,
    name: &'static str,
    /// The kind's editor for a file, for "Open With"; `None` for a kind
    /// that does not show one file.
    opens: Option<OpenFile>,
    /// The kind's editor opened again from a saved session; `None` for one
    /// a restart does not bring back. A build is run again by asking for it.
    reopen: Option<Reopen>,
    title: &'static str,
}

/// An editor made for a file.
type OpenFile = fn(PathBuf) -> Box<dyn Editor>;

/// An editor made again from where a session saved it, at a line where it
/// saved one, or `None` where that is gone.
type Reopen = fn(PathBuf, Option<usize>, &Config) -> Option<Box<dyn Editor>>;

// ========================================================================
// EditorKind
// ========================================================================

impl EditorKind {
    /// Every kind, for reading a stored name back.
    const ALL: [EditorKind; 21] = [
        EditorKind::Agents,
        EditorKind::Compile,
        EditorKind::Dir,
        EditorKind::Diff,
        EditorKind::Extensions,
        EditorKind::Text,
        EditorKind::Git,
        EditorKind::Hex,
        EditorKind::Image,
        EditorKind::Keys,
        EditorKind::Launcher,
        EditorKind::List,
        EditorKind::Notifications,
        EditorKind::Pdf,
        EditorKind::Ports,
        EditorKind::Preview,
        EditorKind::Proc,
        EditorKind::Settings,
        EditorKind::Startup,
        EditorKind::Sys,
        EditorKind::Todo,
    ];

    /// The name a session file records and the icon tables are keyed by.
    pub(in crate::window) fn name(self) -> &'static str {
        match self {
            EditorKind::Extension(id) => id,
            builtin => builtin.info().map_or("", |info| info.name),
        }
    }

    /// The kind a stored name stands for, or `None` for one no longer known.
    pub(in crate::window) fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
            .or_else(|| {
                crate::extensions::view(name).map(|view| EditorKind::Extension(view.id.as_str()))
            })
    }

    /// How the title bar and the window title name the kind.
    pub(in crate::window) fn title(self) -> &'static str {
        match self {
            EditorKind::Extension(id) => {
                crate::extensions::view(id).map_or(id, |view| view.title.as_str())
            }
            builtin => builtin.info().map_or("", |info| info.title),
        }
    }

    /// Everything the window knows of a built-in kind, in one place, so a
    /// kind added is described once. `None` for an extension's, which its
    /// extension describes.
    fn info(self) -> Option<KindInfo> {
        let info = match self {
            EditorKind::Agents => KindInfo::new("agents", "Agents"),
            EditorKind::Compile => KindInfo::new("compile", "Compile"),
            EditorKind::Dir => KindInfo::new("dir", "Dir")
                .kept_buried()
                .with_reopen(|path, _, _| path.is_dir().then(|| boxed(DirEditor::new(path)))),
            EditorKind::Diff => KindInfo::new("diff", "Diff"),
            EditorKind::Extension(_) => return None,
            EditorKind::Git => {
                KindInfo::new("git", "Git")
                    .kept_buried()
                    .with_reopen(|path, _, _| {
                        path.is_dir()
                            .then(|| boxed(GitEditor::new(path, git_editor_command())))
                    })
            }
            EditorKind::Hex => KindInfo::new("hex", "Hex")
                .with_file(|path| boxed(HexEditor::new(path)))
                .with_reopen(|path, _, _| path.is_file().then(|| boxed(HexEditor::new(path)))),
            EditorKind::Image => KindInfo::new("image", "Image")
                .with_file(|path| boxed(ImageEditor::new(path)))
                .with_reopen(|path, _, _| path.is_file().then(|| boxed(ImageEditor::new(path)))),
            EditorKind::Keys => KindInfo::new("keys", "Keyboard Shortcuts"),
            EditorKind::Launcher => KindInfo::new("launcher", "New Pane")
                .with_reopen(|path, _, _| path.is_dir().then(|| boxed(LauncherEditor::new(path)))),
            EditorKind::Notifications => KindInfo::new("notifications", "Notifications"),
            EditorKind::Settings => KindInfo::new("settings", "Settings"),
            EditorKind::Extensions => KindInfo::new("extensions", "Extensions"),
            EditorKind::Pdf => KindInfo::new("pdf", "PDF")
                .with_file(|path| boxed(PdfEditor::new(path)))
                .with_reopen(|path, line, _| {
                    path.is_file()
                        .then(|| boxed(PdfEditor::at_page(path, line)))
                }),
            EditorKind::Preview => KindInfo::new("preview", "Preview")
                .kept_buried()
                .with_reopen(|path, _, _| path.is_file().then(|| boxed(PreviewEditor::new(path)))),
            EditorKind::List => KindInfo::new("list", "Saved List"),
            EditorKind::Ports => KindInfo::new("ports", "Port Monitor"),
            EditorKind::Proc => KindInfo::new("proc", "Process Monitor"),
            EditorKind::Startup => KindInfo::new("startup", "Startup Programs"),
            EditorKind::Sys => KindInfo::new("sys", "Resource Monitor"),
            // The editor opens a file through its own path, which shows
            // what is no text as its bytes.
            EditorKind::Text => KindInfo {
                kept_buried: true,
                ..KindInfo::new("editor", "Text Editor")
            }
            .with_reopen(|path, line, _| TextEditor::restored(path, line).ok().map(boxed)),
            EditorKind::Todo => KindInfo::new("todo", "Todo"),
            EditorKind::View(kind) => KindInfo::new(kind.name(), kind.title()),
        };
        Some(info)
    }
}

// ========================================================================
// KindInfo
// ========================================================================

impl KindInfo {
    /// A kind named `name`, titled `title`, that opens no file and is not
    /// opened again by a restart.
    fn new(name: &'static str, title: &'static str) -> Self {
        Self {
            kept_buried: false,
            name,
            opens: None,
            reopen: None,
            title,
        }
    }

    /// The same, opening a file with `opens`. A kind showing a file on disk
    /// is kept buried by a session.
    fn with_file(self, opens: OpenFile) -> Self {
        Self {
            kept_buried: true,
            opens: Some(opens),
            ..self
        }
    }

    /// The same, opened again from a session by `reopen`.
    /// The same kind, its buried buffers coming back with the session, as
    /// one it can open again from where it was looking.
    fn kept_buried(self) -> Self {
        Self {
            kept_buried: true,
            ..self
        }
    }

    fn with_reopen(self, reopen: Reopen) -> Self {
        Self {
            reopen: Some(reopen),
            ..self
        }
    }
}

/// The saved list of tab `id` as the session keeps it, a buried buffer's
/// when `buried`: its contents, since no file holds them.
fn list_session(id: TabId, slot: PageRef<'_>, buried: bool) -> Option<EditorSession> {
    let list = slot.page.with_kind(ListEditor::saved)?;
    Some(EditorSession {
        buried,
        id: id.0 as usize,
        kind: slot.kind.name().to_string(),
        line: None,
        list: Some(list),
        path: String::new(),
        state: None,
    })
}

/// `editor` boxed, as a tab holds it.
fn boxed(editor: impl Editor + 'static) -> Box<dyn Editor> {
    Box::new(editor)
}

/// The earlier of two deadlines, either of which may be none.
fn earlier(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

// ========================================================================
// App: editors
// ========================================================================

impl App {
    /// Open the keys editor in a tab beside the focused one, or go to the one the
    /// pane already has.
    pub(in crate::window) fn open_keys_editor(&mut self) {
        self.open_built_page(EditorKind::Keys);
    }

    /// Open a directory listing in a tab beside the focused one, rooted where
    /// that tab is looking, or go to the pane's listing already rooted there.
    /// A listing rooted anywhere else is another place, so it is left alone.
    pub(in crate::window) fn open_dir_editor(&mut self) {
        let focused = self.layout().focused();
        // From inside a listing the chord stays put, as every editor's does,
        // rather than opening the folder under its cursor.
        if self
            .open_tabs
            .page(&focused)
            .is_some_and(|slot| slot.kind == EditorKind::Dir)
        {
            return;
        }
        let dir = self.focused_start_dir();
        self.show_dir_editor(dir);
    }

    /// List `dir` in a new tab beside the focused one, as a directory opened
    /// from the terminal's text is, or go to the listing of it the pane has or
    /// a buried one.
    pub(in crate::window) fn open_dir_editor_at(&mut self, dir: PathBuf) {
        self.show_dir_editor(dir);
    }

    /// List `dir` where Dir opens its listings, or go to the listing of it
    /// the pane there has, or a buried one.
    fn show_dir_editor(&mut self, dir: PathBuf) {
        self.record_recent_dir(&dir);
        let rooted_there =
            |editor: &dyn Editor| editor.root_dir().as_deref() == Some(dir.as_path());
        let spot = self.spot_for(self.config.open.dir, Some(EditorKind::Dir));
        if spot == Spot::Focused
            && self
                .show_pane_editor_matching(EditorKind::Dir, &rooted_there)
                .is_some()
        {
            return;
        }
        if let Some(tab) = self.buried_matching(EditorKind::Dir, &rooted_there) {
            self.show_buried_beside(spot, tab);
            return;
        }
        self.show_editor_beside(spot, EditorKind::Dir, Box::new(DirEditor::new(dir)));
    }

    /// Open the working tree's state in a tab beside the focused one, for the
    /// repository containing where that tab is looking. If a view for this
    /// repository is already open, it is reused.
    pub(in crate::window) fn open_git_editor(&mut self) {
        let start = self.focused_start_dir();
        // A view matches when it is of the repository holding `start`, not merely
        // of one above or below it: the home directory's repository is not the
        // project's inside it. A view git has not answered yet knows only where
        // it started, so that is placed the same way.
        // Only the repository's status editor is gone back to: a commit, a
        // log, or a blame read in a tab of its own is not its status.
        let repo = project::repository(&start);
        let matches_repo = |editor: &dyn Editor| {
            editor
                .with_kind(GitEditor::is_status_editor)
                .unwrap_or(false)
                && editor
                    .root_dir()
                    .is_some_and(|root| project::repository(&root) == repo)
        };
        // A visible git status view for this repository in any existing pane takes
        // focus and refreshes, rather than opening a second view.
        let visible_status = self.layout().shown_tabs().into_iter().find(|&tab| {
            self.open_tabs.page(&tab).is_some_and(|slot| {
                slot.kind == EditorKind::Git
                    && slot.page.as_editor().is_some_and(matches_repo)
                    && slot
                        .page
                        .with_kind(GitEditor::is_git_status)
                        .unwrap_or(false)
            })
        });
        if let Some(tab) = visible_status {
            self.show_tab(tab);
            self.resume_editor(tab);
            return;
        }
        // A visible git editor for this repository (e.g. showing a log or blame)
        // takes focus and returns to its status view.
        let visible_git = self.layout().shown_tabs().into_iter().find(|&tab| {
            self.open_tabs.page(&tab).is_some_and(|slot| {
                slot.kind == EditorKind::Git && slot.page.as_editor().is_some_and(matches_repo)
            })
        });
        if let Some(tab) = visible_git {
            self.show_tab(tab);
            self.show_status_editor(tab);
            return;
        }
        // A view already open is read again: asking for the status is asking
        // for what it is now, which the view's watcher may not have seen (a
        // change under a directory it does not watch, or one made while it
        // was showing output).
        if let Some(tab) = self.show_pane_editor_matching(EditorKind::Git, &matches_repo) {
            self.resume_editor(tab);
            return;
        }
        // Where the view looks is decided by the pane it was asked from, before
        // focus moves to the one it opens in.
        let spot = self.spot_for(self.config.open.git, Some(EditorKind::Git));
        if spot == Spot::Focused
            && let Some(tab) = self.show_pane_editor_matching(EditorKind::Git, &matches_repo)
        {
            self.resume_editor(tab);
            return;
        }
        if let Some(tab) = self.buried_matching(EditorKind::Git, &matches_repo) {
            self.show_buried_beside(spot, tab);
            return;
        }
        let editor = GitEditor::new(start, git_editor_command());
        // The view knows nothing until git answers, so its first request goes
        // out with it rather than waiting for a keystroke.
        let first = editor.initial_request();
        let tab_id = self.show_editor_beside(spot, EditorKind::Git, Box::new(editor));
        self.spawn_job(tab_id, first);
    }

    /// Show the differences between the two files `request` names, in a diff
    /// where Git opens its views, read as a commit is.
    pub(in crate::window) fn open_comparison(&mut self, request: CompareRequest) {
        let spot = self.spot_for(self.config.open.git, Some(EditorKind::Git));
        let editor = GitEditor::comparing(request, git_editor_command());
        let first = editor.initial_request();
        let tab_id = self.show_editor_beside(spot, EditorKind::Git, Box::new(editor));
        self.spawn_job(tab_id, first);
    }

    /// Read a git view (a commit, a log, a blame) in a tab of its own beside
    /// the one it was asked from, in the same pane, so closing it goes back
    /// there. A view already open in a tab, shown or buried, is gone to
    /// instead.
    pub(in crate::window) fn open_git_view(&mut self, view: GitViewRequest) {
        let request = view.request.clone();
        let buffers: Vec<BufferId> = self.open_tabs.editor_buffers().map(|(id, _)| id).collect();
        let open = buffers.into_iter().find(|buffer| {
            self.open_tabs.buffer_page(*buffer).is_some_and(|slot| {
                slot.page
                    .with_kind(|git: &GitEditor| git.shows_view(&request))
                    .unwrap_or(false)
            })
        });
        if let Some(buffer) = open {
            self.show_buffer(buffer);
            return;
        }
        let editor = GitEditor::viewing(view, git_editor_command());
        let tab_id = self.show_editor(EditorKind::Git, Box::new(editor));
        self.spawn_job(tab_id, request);
    }

    /// Focus the open git editor for `repo` if one exists, reading it again,
    /// otherwise open a new git editor for `repo` and focus it.
    pub(in crate::window) fn focus_or_open_git_editor(&mut self, repo: PathBuf) {
        let matches_repo = |editor: &dyn Editor| {
            editor.root_dir().is_some_and(|root| {
                repo == root || repo.starts_with(&root) || root.starts_with(&repo)
            })
        };
        let open_tab = self.layout().members().into_iter().find(|&member| {
            self.open_tabs.page(&member).is_some_and(|slot| {
                slot.kind == EditorKind::Git && slot.page.as_editor().is_some_and(matches_repo)
            })
        });
        if let Some(tab) = open_tab {
            self.show_tab(tab);
            self.resume_editor(tab);
        } else if let Some(tab) = self.buried_matching(EditorKind::Git, &matches_repo) {
            let spot = self.spot_for(self.config.open.git, Some(EditorKind::Git));
            self.show_buried_beside(spot, tab);
        } else {
            let spot = self.spot_for(self.config.open.git, Some(EditorKind::Git));
            let editor = GitEditor::new(repo, git_editor_command());
            let first = editor.initial_request();
            let tab_id = self.show_editor_beside(spot, EditorKind::Git, Box::new(editor));
            self.spawn_job(tab_id, first);
        }
    }

    /// Where a tool set to open at `placement` puts what it opens: the
    /// focused pane, or beside the work as [`Self::prefer_other_pane`]
    /// picks for a tab of `kind`.
    pub(in crate::window) fn spot_for(
        &mut self,
        placement: Placement,
        kind: Option<EditorKind>,
    ) -> Spot {
        match placement {
            Placement::Here => {
                self.focus_main_area();
                Spot::Focused
            }
            Placement::Beside => self.prefer_other_pane(kind),
        }
    }

    /// Pick the pane a tab of `kind` (a terminal's for `None`) read beside
    /// the work goes to, and focus it: the pane showing the same tool, else
    /// a page or an editor, else a terminal at its prompt, the pane beside
    /// this one in its row first, then the rest in tree order. A pane
    /// showing an agent or a program at work comes last, what runs there
    /// going on behind the tab; only with no other pane at all is what
    /// opens split off beside this one.
    pub(in crate::window) fn prefer_other_pane(&mut self, kind: Option<EditorKind>) -> Spot {
        self.focus_main_area();
        let focused = self.layout().focused();
        let panes = self.layout().main_shown_tabs();
        let at = panes.iter().position(|tab| *tab == focused).unwrap_or(0);
        let viewport = self.viewport_rect();
        let beside = self
            .layout()
            .side_by_side(viewport)
            .filter(|tab| panes.contains(tab));
        let rest = panes[at + 1..].iter().chain(&panes[..at]).copied();
        let fittest = beside
            .into_iter()
            .chain(rest)
            .filter(|tab| *tab != focused)
            .map(|tab| (self.fit_beside(tab, kind), tab))
            .min_by_key(|(fit, _)| *fit);
        match fittest {
            Some((_, tab)) => {
                self.layout_mut().focus(tab);
                Spot::Focused
            }
            None => Spot::Split,
        }
    }

    /// How well the pane showing `tab` takes a tab of `kind` beside the
    /// work.
    fn fit_beside(&self, tab: TabId, kind: Option<EditorKind>) -> Fit {
        if let Some(slot) = self.open_tabs.page(&tab) {
            return match Some(slot.kind) == kind {
                true => Fit::SameTool,
                false => Fit::Tool,
            };
        }
        let state = self
            .open_tabs
            .buffer_of(&tab)
            .and_then(|terminal| self.tabs.agents.of(terminal));
        let agent = matches!(
            state,
            Some(AgentState::Asking(_) | AgentState::Working | AgentState::Waiting)
        );
        let at_work = self.open_tabs.terminal(&tab).is_some_and(|terminal| {
            terminal.command_running() || terminal.title_facts().program.is_some()
        });
        match agent || at_work {
            false => Fit::Prompt,
            true => Fit::Busy,
        }
    }

    /// Show `editor` at `spot`: a tab of the focused pane, or a pane split
    /// off to its right.
    pub(in crate::window) fn show_editor_beside(
        &mut self,
        spot: Spot,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> TabId {
        match spot {
            Spot::Focused => self.show_editor(kind, editor),
            Spot::Split => self.show_editor_split(kind, editor),
        }
    }

    /// Show buried buffer `buffer` at `spot`, in a new tab, as
    /// [`Self::show_editor_beside`] shows a new editor.
    pub(in crate::window) fn show_buried_beside(&mut self, spot: Spot, buffer: BufferId) {
        let tab = self.alloc_tab_id();
        if let Err(viewer) = self.open_tabs.show(buffer, tab) {
            self.show_tab(viewer);
            return;
        }
        self.focus_main_area();
        match spot {
            Spot::Focused => self.layout_mut().add_tab(tab),
            Spot::Split => self.split_for(tab),
        }
        self.resume_editor(tab);
        self.after_tab_change();
    }

    /// Show `page`, of `kind`, at `spot`, as [`Self::show_editor_beside`]
    /// shows an editor.
    fn show_page_beside(&mut self, spot: Spot, kind: EditorKind, page: Box<dyn Page>) -> TabId {
        if spot == Spot::Focused {
            return self.show_page(kind, page);
        }
        let tab_id = self.alloc_tab_id();
        self.split_for(tab_id);
        self.open_tabs.insert_page(tab_id, kind, page);
        self.after_tab_change();
        tab_id
    }

    /// Move `tab`, just opened in the focused pane, to `spot`: into a pane
    /// split off beside it for [`Spot::Split`].
    pub(in crate::window) fn settle_at(&mut self, spot: Spot, tab: TabId) {
        if spot == Spot::Split && self.layout_mut().close(tab) {
            self.split_for(tab);
            self.after_tab_change();
        }
    }

    /// Split the focused pane vertically and show `editor` in the new half, which
    /// takes focus.
    pub(in crate::window) fn show_editor_split(
        &mut self,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> TabId {
        let tab_id = self.alloc_tab_id();
        self.split_for(tab_id);
        self.open_tabs.insert_editor(tab_id, kind, editor);
        self.after_tab_change();
        tab_id
    }

    /// Split the focused pane vertically for tab `tab`, which takes the new
    /// half and the focus.
    fn split_for(&mut self, tab: TabId) {
        self.layout_mut()
            .split(Direction::Vertical, SPLIT_RATIO, tab);
        self.layout_mut().balance();
    }

    /// Put tab `tab` beside the main tab that last had the keyboard, showing
    /// and focusing it: every tab lives in the main area.
    fn place_in_main_area(&mut self, tab: TabId) {
        self.focus_main_area();
        self.layout_mut().add_tab(tab);
    }

    /// The buried buffer of `kind` matching `predicate`, the most recently
    /// buried first.
    pub(in crate::window) fn buried_matching(
        &self,
        kind: EditorKind,
        predicate: &dyn Fn(&dyn Editor) -> bool,
    ) -> Option<BufferId> {
        self.open_tabs.buried().into_iter().rev().find(|buffer| {
            self.open_tabs.buffer_page(*buffer).is_some_and(|slot| {
                slot.kind == kind && slot.page.as_editor().is_some_and(predicate)
            })
        })
    }

    /// Show the `kind` tab matching `predicate` in the focused pane when it
    /// already has one, the most recently shown first. One that is already
    /// showing stays showing: the editor's chord never steps away from it.
    /// Returns the tab, where there was one.
    fn show_pane_editor_matching(
        &mut self,
        kind: EditorKind,
        predicate: &dyn Fn(&dyn Editor) -> bool,
    ) -> Option<TabId> {
        let focused = self.layout().focused();
        let open = self
            .layout()
            .recent_in_pane(focused)
            .into_iter()
            .find(|tab| {
                self.open_tabs.page(tab).is_some_and(|slot| {
                    slot.kind == kind && slot.page.as_editor().is_some_and(predicate)
                })
            });
        if let Some(tab) = open.filter(|tab| *tab != focused) {
            self.show_tab(tab);
        }
        open
    }

    /// Tell the editors on screen the window took the keyboard back from
    /// another app, which may have changed what they show meanwhile.
    pub(in crate::window) fn tell_editors_of_focus(&mut self) {
        for tab in self.layout().shown_tabs() {
            if let Some(slot) = self.open_tabs.page_mut(&tab) {
                slot.page.on_window_focus();
            }
        }
    }

    /// Have the editor in `tab` read again what it shows, as it does when a tab
    /// that covered it closes.
    pub(in crate::window) fn resume_editor(&mut self, tab: TabId) {
        let Some(slot) = self.open_tabs.page_mut(&tab) else {
            return;
        };
        let outcome = slot.page.on_resume();
        self.act_on_editor_outcome(tab, outcome);
    }

    /// Return the editor in `tab` to its status view and read it again.
    fn show_status_editor(&mut self, tab: TabId) {
        let outcome = self
            .open_tabs
            .page_mut(&tab)
            .and_then(|slot| slot.page.with_kind_mut(GitEditor::show_status));
        if let Some(outcome) = outcome {
            self.act_on_editor_outcome(tab, outcome);
        }
    }

    /// List the comment keywords across the focused tab's project, on the
    /// window's Todo page. The page looks for them on its first tick.
    pub(in crate::window) fn open_todo_editor(&mut self) {
        if let Some(tab) = self.page_tab(EditorKind::Todo) {
            self.switch_to_tab(tab);
            return;
        }
        // Built for the project of the tab it is asked from, before the
        // focus moves to where it opens.
        let Some(page) = self.built_page(EditorKind::Todo) else {
            return;
        };
        let spot = self.spot_for(self.config.open.todo, Some(EditorKind::Todo));
        self.show_page_beside(spot, EditorKind::Todo, page);
    }

    /// Show the Markdown file in front rendered, in another pane, following
    /// its text as it is written. The focus stays on the file.
    pub(in crate::window) fn open_markdown_preview(&mut self) {
        let focused = self.layout().focused();
        let path = self
            .open_tabs
            .page(&focused)
            .and_then(|slot| slot.page.as_editor().and_then(|editor| editor.snapshot()))
            .map(|target| target.path)
            .filter(|path| {
                PreviewEditor::handles(path) && winter_base::remote::parse(path).is_none()
            });
        let Some(path) = path else {
            self.notify(HostNotice::NoMarkdown);
            return;
        };
        if let Some(buffer) =
            self.buffer_holding(EditorKind::Preview, |editor| editor.holds_file(&path))
        {
            self.go_to_buffer(buffer);
            self.set_focus(focused);
            return;
        }
        let spot = self.prefer_other_pane(Some(EditorKind::Preview));
        self.show_editor_beside(
            spot,
            EditorKind::Preview,
            Box::new(PreviewEditor::new(path)),
        );
        self.set_focus(focused);
    }

    /// Tell, as error notifications, of each editor a panic stopped since
    /// last asked, wherever its tab is. Says whether any was told.
    pub(in crate::window) fn announce_stopped_editors(&mut self) -> bool {
        // Through the trait object itself: the box, asked as it is, is just
        // a box.
        let mut failures: Vec<Notice> = self
            .open_tabs
            .buffers_mut()
            .filter_map(|buffer| {
                (**buffer.editor.get_mut())
                    .as_any_mut()
                    .downcast_mut::<Guarded<Box<dyn Editor>>>()?
                    .take_failure()
            })
            .collect();
        failures.extend(self.open_tabs.own_pages_mut().filter_map(|page| {
            (**page)
                .as_any_mut()
                .downcast_mut::<Guarded<Box<dyn Page>>>()?
                .take_failure()
        }));
        let told = !failures.is_empty();
        for failure in failures {
            self.notify(failure);
        }
        told
    }

    /// Hand each view following a file's text (a Markdown preview) that
    /// text from the editor holding it, where it has changed or its cursor
    /// has moved. Says whether any view took something.
    pub(in crate::window) fn feed_followers(&mut self) -> bool {
        let followers: Vec<(TabId, PathBuf, Option<usize>)> = self
            .open_tabs
            .pages()
            .filter_map(|(tab, slot)| {
                let (path, known) = slot.page.with_kind(PreviewEditor::follows_text).flatten()?;
                Some((*tab, path, known))
            })
            .collect();
        let mut any = false;
        for (tab, path, known) in followers {
            // From the editor holding the text, shown or buried.
            let own = self.open_tabs.buffer_of(&tab);
            let text = self
                .open_tabs
                .editor_buffers()
                .filter(|(other, _)| Some(*other) != own)
                .find_map(|(_, held)| {
                    held.editor
                        .borrow()
                        .with_kind(|text: &TextEditor| text.shared_text(&path, known))
                        .flatten()
                });
            let Some(text) = text else {
                continue;
            };
            let taken = self.open_tabs.page_mut(&tab).and_then(|slot| {
                slot.page
                    .with_kind_mut(|preview: &mut PreviewEditor| preview.take_shared_text(text))
            });
            any |= taken == Some(true);
        }
        any
    }

    /// The scratch file, a page kept beside the settings for notes that
    /// belong to no project, made the first time it is asked for.
    pub(in crate::window) fn open_scratch(&mut self) {
        let path = crate::config::config_dir().join(SCRATCH_FILE);
        if !path.exists()
            && let Err(e) = std::fs::create_dir_all(crate::config::config_dir())
                .and_then(|()| std::fs::write(&path, ""))
        {
            self.notify(HostNotice::ScratchFailed(e.to_string()));
            return;
        }
        self.open_path_editor(OpenTarget::file(path));
    }

    /// Two directory listings side by side, as a two-pane file manager:
    /// each copies and moves to the other's directory by default, and `=`
    /// with nothing marked compares the two.
    pub(in crate::window) fn open_commander(&mut self) {
        let start = self.focused_start_dir();
        self.show_editor(EditorKind::Dir, Box::new(DirEditor::new(start.clone())));
        self.show_editor_split(EditorKind::Dir, Box::new(DirEditor::new(start)));
    }

    /// Show the machine's processes in a tab of their own. The monitor asks
    /// for its own first snapshot on the next tick.
    pub(in crate::window) fn open_proc_editor(&mut self) {
        self.open_built_page(EditorKind::Proc);
    }

    /// Show the machine's CPU, memory, traffic, disks, and GPUs in a tab of
    /// their own.
    pub(in crate::window) fn open_sys_editor(&mut self) {
        self.open_built_page(EditorKind::Sys);
    }

    /// Show every socket and the process holding it in a tab of their own.
    pub(in crate::window) fn open_ports_editor(&mut self) {
        self.open_built_page(EditorKind::Ports);
    }

    /// Show what starts on its own in a tab of its own.
    pub(in crate::window) fn open_startup_editor(&mut self) {
        self.open_built_page(EditorKind::Startup);
    }

    /// Refresh each editor whose tick came due by `now`, then note when each
    /// next wants one, and say when the earliest does. An editor that asks for a
    /// later tick than it did keeps the earlier one, and may be ticked before
    /// it has anything to do, unless it called the earlier one off.
    pub(in crate::window) fn tick_editors(&mut self, now: Instant) -> Option<Instant> {
        // One tick per buffer, however many tabs show it, and one for a
        // buried buffer seeing its work through.
        let is_due = |tick_at: Option<Instant>| tick_at.is_some_and(|at| at <= now);
        let mut due: Vec<Owner> = self
            .open_tabs
            .editor_buffers()
            .filter(|(_, held)| is_due(held.tick_at))
            .map(|(buffer, _)| Owner::Buffer(buffer))
            .collect();
        due.extend(
            self.open_tabs
                .pages()
                .filter(|(_, slot)| slot.buffer.is_none() && is_due(slot.tick_at))
                .map(|(tab, _)| Owner::Page(*tab)),
        );
        for owner in due {
            let Some(slot) = self.open_tabs.owner_page_mut(owner) else {
                continue;
            };
            *slot.tick_at = None;
            let outcome = slot.page.on_tick(now);
            self.act_on_owner_outcome(owner, outcome);
        }
        let pages = self
            .open_tabs
            .page_ticks_mut()
            .filter_map(|(page, tick_at)| {
                let cancelled = page.take_cancelled_tick();
                let kept = tick_at.filter(|kept| Some(*kept) != cancelled);
                *tick_at = earlier(kept, page.next_tick());
                *tick_at
            })
            .min();
        let editors = self
            .open_tabs
            .buffers_mut()
            .filter_map(|slot| {
                // Taken whatever happens next, so a deadline called off never
                // lingers to be matched against a later one.
                let cancelled = slot.editor.get_mut().take_cancelled_tick();
                // A buried buffer does nothing on a timer: it is ticked only
                // to see work already under way through, and catches up on
                // the rest once a pane shows it again.
                if slot.buried_at.is_some() && !slot.editor.borrow().has_work_in_flight() {
                    slot.tick_at = None;
                    return None;
                }
                let kept = slot.tick_at.filter(|kept| Some(*kept) != cancelled);
                slot.tick_at = earlier(kept, slot.editor.borrow().next_tick());
                slot.tick_at
            })
            .min();
        let floating = self.tick_floating_editor(now);
        earlier(earlier(pages, editors), floating)
    }

    /// Open `target`'s file in a tab beside the focused one, in whichever
    /// editor can show it.
    ///
    /// A directory is listed in Dir. A PDF or a picture goes to its viewer, an SVG included: drawn, as
    /// a picture is, while "Open With" opens its markup in the editor.
    /// Everything else is the editor's.
    pub(in crate::window) fn open_path_editor(&mut self, target: OpenTarget) {
        // A folder is listed rather than edited.
        if winter_base::remote::parse(&target.path).is_none() && target.path.is_dir() {
            self.open_dir_editor_at(target.path);
            return;
        }
        self.record_recent_file(&target.path);
        self.open_file_editor(target);
    }

    /// Open `target`, a file, in the editor that shows its kind, or go to
    /// the tab already showing it; recorded nowhere.
    pub(in crate::window) fn open_file_editor(&mut self, target: OpenTarget) {
        // The viewers read from the local disk alone.
        let local = winter_base::remote::parse(&target.path).is_none();
        // Only a tab of the editor this opens is brought back: one chosen
        // with Open With (the file's bytes, a preview) is not what a plain
        // open asks for, and a file shown as bytes once is read again.
        let kind = match local {
            true if PdfEditor::handles(&target.path) => EditorKind::Pdf,
            true if ImageEditor::handles(&target.path) => EditorKind::Image,
            _ => EditorKind::Text,
        };
        if self.reveal_held_file(&target, Some(kind)) {
            return;
        }
        if local && PdfEditor::handles(&target.path) {
            self.show_editor(EditorKind::Pdf, Box::new(PdfEditor::new(target.path)));
            return;
        }
        if local && ImageEditor::handles(&target.path) {
            self.show_editor(EditorKind::Image, Box::new(ImageEditor::new(target.path)));
            return;
        }
        self.open_text_editor(target);
    }

    /// Show the tab in the focused pane that already has `target`'s file
    /// open, of `kind` where one is named, at `target`'s line, rather than
    /// opening the file a second time: an editor holding it in a buffer
    /// behind another brings that buffer forward. Returns whether there was
    /// such a tab.
    pub(in crate::window) fn reveal_held_file(
        &mut self,
        target: &OpenTarget,
        kind: Option<EditorKind>,
    ) -> bool {
        let focused = self.layout().focused();
        let (tab, held) = match self.pane_tab_holding(focused, kind, &target.path) {
            Some(found) => found,
            None => {
                let Some((buffer, held)) = self.any_buffer_holding(kind, &target.path) else {
                    return false;
                };
                // Shown elsewhere, its tab; buried, a new tab here.
                let tab = match self.open_tabs.tab_of(buffer) {
                    Some(tab) => tab,
                    None => {
                        self.show_buffer(buffer);
                        self.layout().focused()
                    }
                };
                (tab, held)
            }
        };
        let target = OpenTarget {
            path: held,
            ..target.clone()
        };
        if let Some(slot) = self.open_tabs.page_mut(&tab) {
            // Through the outcome, as a file joining the editor is, so one
            // that could not be read again says so now.
            if slot
                .page
                .as_editor_mut()
                .is_some_and(|editor| editor.open_file(target))
            {
                let outcome = slot.page.on_resume();
                self.act_on_editor_outcome(tab, outcome);
            }
        }
        if tab != focused {
            self.switch_to_tab(tab);
        }
        true
    }

    /// Open `target`'s file beside the tab `from` asked for it from, so that
    /// tab stays in sight: in the pane [`Self::prefer_other_pane`] picks when
    /// `from` has the focus, splitting one off where none fits, else where
    /// the focus is.
    pub(in crate::window) fn open_beside(&mut self, from: TabId, target: OpenTarget) {
        if self.layout().focused() != from {
            self.open_path_editor(target);
            return;
        }
        let local = winter_base::remote::parse(&target.path).is_none();
        let kind = match local {
            true if PdfEditor::handles(&target.path) => EditorKind::Pdf,
            true if ImageEditor::handles(&target.path) => EditorKind::Image,
            _ => EditorKind::Text,
        };
        if self.prefer_other_pane(Some(kind)) == Spot::Focused {
            self.open_path_editor(target);
            return;
        }
        self.record_recent_file(&target.path);
        if local && PdfEditor::handles(&target.path) {
            self.show_editor_split(EditorKind::Pdf, Box::new(PdfEditor::new(target.path)));
            return;
        }
        if local && ImageEditor::handles(&target.path) {
            self.show_editor_split(EditorKind::Image, Box::new(ImageEditor::new(target.path)));
            return;
        }
        match TextEditor::at(target) {
            Ok(mut editor) => {
                let outcome = editor.on_resume();
                let tab = self.show_editor_split(EditorKind::Text, Box::new(editor));
                self.act_on_editor_outcome(tab, outcome);
            }
            Err(e) => self.notify(HostNotice::OpenFailed(e.to_string())),
        }
    }

    /// Show `path` in the PDF viewer at `mark`, or as it is without one: a
    /// tab already showing it is brought up and moved there, else one is
    /// opened in this pane, or with `beside` in the other pane (a tab there
    /// showing it being taken first).
    pub(in crate::window) fn show_in_pdf(
        &mut self,
        path: PathBuf,
        mark: Option<PdfMark>,
        beside: bool,
    ) {
        let here = self.layout().tabs_in_pane(self.layout().focused());
        // Shown beside, never in the focused pane, where the source is.
        let open = self
            .buffer_holding(EditorKind::Pdf, |editor| editor.holds_file(&path))
            .filter(|buffer| {
                !beside
                    || !self
                        .open_tabs
                        .views_of_buffer(*buffer)
                        .iter()
                        .any(|view| here.contains(view))
            });
        let tab = match open.and_then(|buffer| self.go_to_buffer(buffer)) {
            Some(tab) => tab,
            None if beside => {
                let spot = self.prefer_other_pane(Some(EditorKind::Pdf));
                self.show_editor_beside(spot, EditorKind::Pdf, Box::new(PdfEditor::new(path)))
            }
            None => self.show_editor(EditorKind::Pdf, Box::new(PdfEditor::new(path))),
        };
        if let (Some(mark), Some(slot)) = (mark, self.open_tabs.page_mut(&tab)) {
            slot.page
                .with_kind_mut(|pdf: &mut PdfEditor| pdf.show_mark(mark));
        }
        self.dirty = true;
    }

    /// Open `target`'s file as editable text in a tab beside the focused one,
    /// so closing it returns to the tab the file was opened from.
    ///
    /// A file the editor will not open (binary, not UTF-8, too large) says
    /// so and stays closed; `C-o` hands those to `$EDITOR`.
    pub(in crate::window) fn open_text_editor(&mut self, target: OpenTarget) {
        // A remote file, and a large one, is read off the window's thread,
        // and opens once read.
        let large = std::fs::metadata(&target.path)
            .is_ok_and(|meta| meta.len() > winter_model::text_file::LARGE_BYTES);
        if large || winter_base::remote::remote_of(&target.path).is_some() {
            self.read_text_off_thread(target, None);
            return;
        }
        let path = target.path.clone();
        match TextEditor::at(target) {
            Ok(mut editor) => {
                let outcome = editor.on_resume();
                let tab_id = self.show_editor(EditorKind::Text, Box::new(editor));
                self.act_on_editor_outcome(tab_id, outcome);
            }
            Err(e) => self.say_text_not_opened(path, e),
        }
    }

    /// Say why the file at `path` did not open as text: one that is no text
    /// is shown as its bytes instead.
    pub(in crate::window) fn say_text_not_opened(&mut self, path: PathBuf, e: std::io::Error) {
        let local = winter_base::remote::parse(&path).is_none();
        if e.kind() == std::io::ErrorKind::InvalidData && path.is_file() && local {
            self.open_hex_editor(path);
            self.notify(HostNotice::ShownAsBytes(e.to_string()));
            return;
        }
        self.notify(HostNotice::OpenFailed(e.to_string()));
    }

    /// Open `path` in the hex viewer/editor, or go to the tab already showing it.
    pub(in crate::window) fn open_hex_editor(&mut self, path: PathBuf) {
        if self.reveal_held_file(&OpenTarget::file(path.clone()), Some(EditorKind::Hex)) {
            return;
        }
        self.show_editor(EditorKind::Hex, Box::new(HexEditor::new(path)));
    }

    /// Open `path` in an editor tab of its own for a program blocked on it
    /// (`git commit` waiting on its message), answering `waiter` when the tab
    /// goes. Never joins an editor already up, since closing that one is not
    /// the end of this edit.
    pub(in crate::window) fn open_waited_editor(&mut self, path: PathBuf, waiter: EditWaiter) {
        let start = self.focused_start_dir();
        let spot = self.spot_for(self.config.open.commit_message, Some(EditorKind::Text));
        match TextEditor::new(path, None) {
            Ok(text) => {
                let with_changes = text.edits_commit();
                let text = Box::new(text.with_waiter(waiter));
                let message = self.show_editor_beside(spot, EditorKind::Text, text);
                if with_changes {
                    self.show_staged_beside(message, start);
                }
            }
            Err(e) => self.notify(HostNotice::OpenFailed(e.to_string())),
        }
    }

    /// Add what is staged in the repository containing `start` as a tab in
    /// `message`'s pane, so the change a commit message describes is one tab
    /// away without a pane of its own. The message stays the one showing, and
    /// the tab goes when the message does.
    fn show_staged_beside(&mut self, message: TabId, start: PathBuf) {
        let git = GitEditor::staged_diff(start, git_editor_command());
        let first = git.initial_request();
        let diff = self.show_editor(EditorKind::Git, Box::new(git));
        self.set_focus(message);
        self.host.commit_companions.insert(message, diff);
        self.spawn_job(diff, first);
        self.after_tab_change();
    }

    /// Open the file browser where the focused terminal points, else over its
    /// working directory (see [`Self::browser_place_at_point`]), listing a
    /// directory a row at a time. The chord that opened it closes it again.
    pub(in crate::window) fn open_file_browser(&mut self) {
        let place = self.browser_place_at_point();
        self.toggle_picker("browser", |_| {
            Some(Box::new(crate::window::picker::sources::BrowserSource::at(
                place,
            )))
        });
    }

    /// The editor tabs as a session saves them: each that can say where it was.
    pub(in crate::window) fn editor_sessions(&self) -> Vec<EditorSession> {
        let mut sessions = self.editor_sessions_in(self.layout());
        sessions.extend(self.buried_sessions());
        sessions
    }

    /// The buried buffers that can open again from where they were looking,
    /// to come back buried: an editor of text, a picture, a PDF, or bytes, a
    /// directory listing, a git view, a Markdown preview, a saved list. A
    /// buried build or comparison, whose contents are on no disk, is not
    /// kept.
    pub(in crate::window) fn buried_sessions(&self) -> Vec<EditorSession> {
        self.open_tabs
            .buried()
            .into_iter()
            .filter_map(|buffer| {
                let slot = self.open_tabs.buffer_page(buffer)?;
                let id = self.saved_id_of(buffer);
                if slot.kind == EditorKind::List {
                    return list_session(id, slot, true);
                }
                if !slot.kind.info().is_some_and(|info| info.kept_buried) {
                    return None;
                }
                let editor = slot.page.as_editor()?;
                let at = editor.snapshot()?;
                Some(EditorSession {
                    buried: true,
                    id: id.0 as usize,
                    kind: slot.kind.name().to_string(),
                    line: at.line,
                    list: None,
                    path: at.path.to_string_lossy().to_string(),
                    state: editor.session_state(),
                })
            })
            .collect()
    }

    /// The same, of the editor tabs in `layout` alone.
    pub(in crate::window) fn editor_sessions_in(&self, layout: &Layout) -> Vec<EditorSession> {
        self.open_tabs
            .pages()
            .filter(|(id, _)| layout.contains(**id))
            .filter_map(|(id, slot)| {
                // A page is kept by its kind alone: it is built afresh.
                if slot.buffer.is_none() {
                    return Some(EditorSession {
                        buried: false,
                        id: id.0 as usize,
                        kind: slot.kind.name().to_string(),
                        line: None,
                        list: None,
                        path: String::new(),
                        state: None,
                    });
                }
                if slot.kind == EditorKind::List {
                    return list_session(*id, slot, false);
                }
                let editor = slot.page.as_editor()?;
                let at = editor.snapshot()?;
                Some(EditorSession {
                    buried: false,
                    id: id.0 as usize,
                    kind: slot.kind.name().to_string(),
                    line: at.line,
                    list: None,
                    path: at.path.to_string_lossy().to_string(),
                    state: editor.session_state(),
                })
            })
            .collect()
    }

    /// Open a saved editor tab again as tab `id`, outside the layout, which the
    /// restore rebuilds from the session. `false` for an editor that cannot be
    /// opened there any more (a file since deleted, a kind no longer known).
    pub(in crate::window) fn restore_editor(&mut self, id: TabId, saved: &EditorSession) -> bool {
        let Some(kind) = EditorKind::from_name(&saved.kind) else {
            return false;
        };
        if let Some(page) = self.built_page(kind) {
            self.open_tabs.insert_page(id, kind, page);
            return true;
        }
        if let Some(list) = saved.list.as_ref().filter(|_| kind == EditorKind::List) {
            self.open_tabs
                .insert_editor(id, kind, Box::new(ListEditor::from_saved(list)));
            return true;
        }
        let reopen = kind.info().and_then(|info| info.reopen);
        let Some(mut editor) =
            reopen.and_then(|reopen| reopen(PathBuf::from(&saved.path), saved.line, &self.config))
        else {
            return false;
        };
        if let Some(state) = &saved.state {
            editor.restore_session_state(state);
        }
        // A view that knows nothing until git answers has to ask, as it does
        // when opened; restored without the request it would wait for ever.
        let first = editor.with_kind(GitEditor::initial_request);
        self.open_tabs.insert_editor(id, kind, editor);
        if let Some(first) = first {
            self.spawn_job(id, first);
        }
        true
    }

    /// Open `editor` in a new tab beside the focused one and show it. Returns
    /// the tab it went into.
    pub(in crate::window) fn show_editor(
        &mut self,
        kind: EditorKind,
        editor: Box<dyn Editor>,
    ) -> TabId {
        let tab_id = self.alloc_tab_id();
        self.insert_editor_tab(tab_id, kind, editor);
        tab_id
    }

    /// Put `editor` into the layout as tab `tab_id`, in the main area.
    fn insert_editor_tab(&mut self, tab_id: TabId, kind: EditorKind, editor: Box<dyn Editor>) {
        self.open_tabs.insert_editor(tab_id, kind, editor);
        self.place_in_main_area(tab_id);
        self.after_tab_change();
        // Extensions hear of the file at once.
        self.watch_for_extensions();
    }

    /// Go to the window's `kind` page wherever it is, else open the page
    /// `make` builds beside the focused tab: a window has one of each.
    pub(in crate::window) fn open_page(
        &mut self,
        kind: EditorKind,
        make: impl FnOnce(&Self) -> Box<dyn Page>,
    ) -> TabId {
        if let Some(tab) = self.page_tab(kind) {
            self.switch_to_tab(tab);
            return tab;
        }
        let page = make(self);
        self.show_page(kind, page)
    }

    /// [`Self::open_page`] for a page [`Self::built_page`] builds.
    pub(in crate::window) fn open_built_page(&mut self, kind: EditorKind) {
        if let Some(tab) = self.page_tab(kind) {
            self.switch_to_tab(tab);
            return;
        }
        if let Some(page) = self.built_page(kind) {
            self.show_page(kind, page);
        }
    }

    /// The `kind` page as Winter's state has it now, built fresh, as a page
    /// always can be: `None` for a kind that is no page, or one only its
    /// extension can build.
    pub(in crate::window) fn built_page(&self, kind: EditorKind) -> Option<Box<dyn Page>> {
        let page: Box<dyn Page> = match kind {
            EditorKind::Agents => {
                Box::new(AgentsPage::new(project::root(&self.focused_start_dir())))
            }
            #[cfg(feature = "wasm-extensions")]
            EditorKind::Extensions => Box::new(crate::editors::extensions::ExtensionsPage::new(
                crate::extensions::manage::Places::user()?,
            )),
            #[cfg(not(feature = "wasm-extensions"))]
            EditorKind::Extensions => return None,
            EditorKind::Keys => Box::new(KeysEditor::new(
                &self.keymap,
                window_commands(&self.keymap),
                &self.config.keybindings,
            )),
            EditorKind::Notifications => Box::new(NotificationsEditor::new(
                self.parts.notification_entries(),
                now_seconds(),
            )),
            EditorKind::Ports => Box::new(PortsEditor::new()),
            EditorKind::Proc => Box::new(ProcEditor::new()),
            EditorKind::Settings => Box::new(SettingsEditor::new(self.build_settings_page())),
            EditorKind::Startup => Box::new(StartupEditor::new()),
            EditorKind::Sys => Box::new(SysEditor::new()),
            EditorKind::Todo => Box::new(TodoPage::new(
                project::root(&self.focused_start_dir()),
                &self.config.todo_keywords,
            )),
            EditorKind::Compile
            | EditorKind::Diff
            | EditorKind::Dir
            | EditorKind::Extension(_)
            | EditorKind::Git
            | EditorKind::Hex
            | EditorKind::Image
            | EditorKind::Launcher
            | EditorKind::List
            | EditorKind::Pdf
            | EditorKind::Preview
            | EditorKind::Text
            | EditorKind::View(_) => return None,
        };
        Some(page)
    }

    /// The window's tab on its `kind` page, wherever it is.
    pub(in crate::window) fn page_tab(&self, kind: EditorKind) -> Option<TabId> {
        self.layout().members().into_iter().find(|tab| {
            self.open_tabs
                .page(tab)
                .is_some_and(|slot| slot.kind == kind && slot.buffer.is_none())
        })
    }

    /// Show `page`, of `kind`, as a new tab beside the focused one.
    pub(in crate::window) fn show_page(&mut self, kind: EditorKind, page: Box<dyn Page>) -> TabId {
        let tab_id = self.alloc_tab_id();
        self.open_tabs.insert_page(tab_id, kind, page);
        self.place_in_main_area(tab_id);
        self.after_tab_change();
        tab_id
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests;

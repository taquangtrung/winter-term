//! Tabs within a pane: opening, showing, cycling, reordering, and closing them,
//! and the recency walk across the focused pane's strip.

use std::collections::HashMap;
use std::time::Instant;

use winter_model::layout::{FocusDir, Layout, Region, TabId};

use winter_pty::CommandBuilder;
use winter_terminal::session::Terminal;

use crate::window::editor::buffers::{BufferId, Owner};
use crate::window::editor::{Closing, EditorKind};
use crate::window::layout::mux_terminals::end_terminal_session;
use crate::window::layout::open_tabs::Released;
use crate::window::notice::{DeletedFilesClosed, Failure, HostSession, MuxStarted, WindowNotice};
use crate::window::strip::StripHit;
use crate::window::{App, DEFAULT_COLS, DEFAULT_ROWS};

// ========================================================================
// Constants
// ========================================================================

/// How many closed tabs are kept to reopen.
const CLOSED_KEPT: usize = 20;

/// Said when there is no closed tab left to reopen.
pub(in crate::window) const NOTHING_CLOSED: &str = "no closed tab to reopen";

// ========================================================================
// Data Structures
// ========================================================================

/// The window's layout of panes and the state of the strips drawn over
/// them: hover, an in-progress drag, the rename prompt, and a recency walk.
pub(in crate::window) struct TabsState {
    /// How the agent in each terminal that runs one stands, as its hook or
    /// its output last said; desktop notices it is still owed.
    pub(in crate::window) agents: crate::window::agents::AgentStates,
    /// The tabs closed most recently, the last closed last: what reopening a
    /// closed tab brings back, at most [`CLOSED_KEPT`] of them.
    pub(in crate::window) closed: Vec<ClosedTab>,
    /// The split tree of panes.
    pub(in crate::window) layout: Layout,
    /// When each tab in a strip but out of sight stopped being shown, for
    /// burying the idle ones (see [`App::bury_idle_tabs`]).
    pub(in crate::window) hidden_since: HashMap<TabId, Instant>,
    /// What each buffer or page is called, by the user and by its program:
    /// a buffer's name stays with it while it is buried.
    pub(in crate::window) labels: HashMap<Owner, TabLabel>,
    /// What was shown at the last frame, a buffer or a page, and a tab
    /// showing it: the only pages, editors, and views that do work of their
    /// own.
    pub(in crate::window) shown: HashMap<Owner, TabId>,
    /// The focused pane's recency order, frozen while the recency commands
    /// step through it, so repeated steps walk usage history instead of
    /// reshuffling it. `None` once a deliberate switch ends the walk.
    pub(in crate::window) recent_walk: Option<RecentWalk>,
    /// Pane-strip element currently under the cursor; drives hover highlights.
    pub(in crate::window) strip_hover: StripHit,
}

/// A tab closed, as reopening it brings it back: an editor whose buffer was
/// buried, as it was left, or a terminal, whose program is gone, as a new
/// shell where it last stood.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum ClosedTab {
    /// A buffer buried: an editor's, or a terminal with its program.
    Buried(BufferId),
    /// A terminal, by the directory its shell was in.
    Terminal(Option<String>),
}

/// What a tab is called: the name the user gave it, which wins, and the
/// title its program set (OSC 0/2).
#[derive(Clone, Debug, Default)]
pub(in crate::window) struct TabLabel {
    pub(in crate::window) name: Option<String>,
    pub(in crate::window) title: Option<String>,
}

/// A recency walk in progress: the order it walks, where it has got to, and
/// whether it walks only the tabs of one kind.
pub(in crate::window) struct RecentWalk {
    pub(in crate::window) at: usize,
    pub(in crate::window) of_kind: bool,
    pub(in crate::window) order: Vec<TabId>,
}

impl Default for TabsState {
    /// A fresh window: one pane holding one tab.
    fn default() -> Self {
        Self {
            agents: Default::default(),
            closed: Vec::new(),
            hidden_since: HashMap::new(),
            layout: Layout::new(),
            labels: HashMap::new(),
            shown: HashMap::new(),
            recent_walk: None,
            strip_hover: StripHit::None,
        }
    }
}

// ========================================================================
// TabsState Implementations
// ========================================================================

impl TabsState {
    /// The name the user gave `owner`, if any.
    pub(in crate::window) fn name(&self, owner: Owner) -> Option<&str> {
        self.labels.get(&owner)?.name.as_deref()
    }

    /// Name `owner`, or drop its name with `None` or an empty one.
    pub(in crate::window) fn set_name(&mut self, owner: Owner, name: Option<String>) {
        self.labels.entry(owner).or_default().name = name.filter(|name| !name.is_empty());
    }

    /// The title the program in `owner` set, if it set one.
    pub(in crate::window) fn program_title(&self, owner: Owner) -> Option<&str> {
        self.labels.get(&owner)?.title.as_deref()
    }

    /// Record the title the program in `owner` set.
    pub(in crate::window) fn set_program_title(&mut self, owner: Owner, title: String) {
        self.labels.entry(owner).or_default().title = Some(title);
    }

    /// Forget the title the program in `owner` set, once it has finished.
    pub(in crate::window) fn clear_program_title(&mut self, owner: Owner) {
        if let Some(label) = self.labels.get_mut(&owner) {
            label.title = None;
        }
    }
}

// ========================================================================
// App: tabs
// ========================================================================

impl App {
    // --------------------------------------------------------------------
    // Layout access
    // --------------------------------------------------------------------

    /// The window's layout.
    pub(in crate::window) fn layout(&self) -> &Layout {
        &self.tabs.layout
    }

    /// The window's layout, mutably, placing new tabs as `tabs { new-tab }`
    /// says.
    pub(in crate::window) fn layout_mut(&mut self) -> &mut Layout {
        // Set here, every layout a workspace or a restore puts in place
        // follows the setting as it stands.
        self.tabs.layout.set_new_tabs(self.config.tabs.new_tab);
        &mut self.tabs.layout
    }

    // --------------------------------------------------------------------
    // Opening
    // --------------------------------------------------------------------

    /// Open a new terminal tab beside the focused one and show it.
    pub(in crate::window) fn new_tab(&mut self) {
        // Open the new tab where the focused tab was being used rather than
        // at the process default (usually `$HOME`): beside an editor that is the
        // directory the editor is looking at, not a shell's own.
        let cwd = self.focused_start_cwd();
        self.new_terminal_tab(cwd);
    }

    /// Bring back the tab closed most recently: an editor as it was left, a
    /// terminal buried with its program as it runs now, any other terminal as
    /// a new shell where it stood. A buried tab since gone is passed over for
    /// the one closed before it.
    pub(in crate::window) fn reopen_closed_tab(&mut self) {
        while let Some(closed) = self.tabs.closed.pop() {
            match closed {
                ClosedTab::Buried(buffer) if self.open_tabs.is_buried(buffer) => {
                    self.show_buffer(buffer);
                    return;
                }
                ClosedTab::Buried(_) => continue,
                ClosedTab::Terminal(cwd) => {
                    self.new_terminal_tab(cwd);
                    return;
                }
            }
        }
        self.notify(WindowNotice::NothingClosed);
    }

    /// Open a terminal tab beside the focused one, its shell started in
    /// `cwd`, and show it.
    pub(in crate::window) fn new_terminal_tab(&mut self, cwd: Option<String>) {
        let id = self.alloc_tab_id();
        let (cols, rows) = self.focused_grid_size();
        let shell = self.config.active_shell().map(String::from);
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        let Some(terminal) = self.spawn_terminal_or_notify(
            cols.max(1),
            rows.max(1),
            shell.as_deref(),
            scrollback,
            cwd.as_deref(),
        ) else {
            return;
        };
        self.push_new_tab(id, terminal);
    }

    /// Open a terminal tab beside the focused one running `argv`, the
    /// program first, started in `cwd`, and show it. The tab's program ends
    /// with it, as a terminal's does; no shell runs it, so nothing in `argv`
    /// needs quoting. An error when the program could not be started.
    pub(in crate::window) fn open_program_tab(
        &mut self,
        argv: &[String],
        cwd: Option<String>,
    ) -> anyhow::Result<()> {
        let Some((program, args)) = argv.split_first() else {
            anyhow::bail!("no program to run");
        };
        let id = self.alloc_tab_id();
        let (cols, rows) = self.focused_grid_size();
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        let mut command = CommandBuilder::new(program);
        command.args(args);
        if let Some(cwd) = cwd {
            command.cwd(cwd);
        }
        let terminal = Terminal::with_command(cols.max(1), rows.max(1), command, scrollback)?;
        self.push_new_tab(id, terminal);
        Ok(())
    }

    /// Open a new window running the binary in a new process.
    pub(in crate::window) fn new_window(&mut self) {
        let Some(exe) = winter_terminal::session::runnable_current_exe() else {
            self.notify(WindowNotice::NewWindowNoBinary);
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        if let Some(cwd) = self.focused_start_cwd() {
            cmd.env("WINTER_CWD", &cwd);
            cmd.current_dir(&cwd);
        }
        // The new window keeps no terminal of this one's: it reads no input
        // from it and writes nowhere it is watching.
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        match cmd.spawn() {
            // Waited for on a thread of its own, so a window closed before
            // this one is reaped then, not left a zombie until this one exits.
            Ok(mut child) => {
                let reaper = std::thread::Builder::new()
                    .name("winter window reap".into())
                    .spawn(move || {
                        let _ = child.wait();
                    });
                if let Err(e) = reaper {
                    eprintln!("winter: could not watch the new window: {e}");
                }
            }
            Err(e) => self.notify(WindowNotice::NewWindowFailed(e.to_string())),
        }
    }

    /// Open a new tab whose terminal is attached to a running mux session;
    /// the session's buffered output replays into it.
    pub(in crate::window) fn new_mux_tab(&mut self, session: &str) {
        self.new_mux_tab_at(&winter_mux::server::default_socket_path(), session);
    }

    /// Open a new tab attached to a session on the mux server at `path`.
    pub(in crate::window) fn new_mux_tab_at(&mut self, path: &str, session: &str) {
        let id = self.alloc_tab_id();
        let (cols, rows) = self.focused_grid_size();
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        match Terminal::new_mux_at(path, cols.max(1), rows.max(1), session, scrollback) {
            Ok(terminal) => {
                self.notify(WindowNotice::AttachedMux(session.to_string()));
                self.push_new_tab(id, terminal);
            }
            Err(e) => self.notify(WindowNotice::AttachFailed(Failure {
                error: e.to_string(),
                what: session.to_string(),
            })),
        }
    }

    /// Open a new tab attached to a session on a mux server reached over ssh
    /// at `host`.
    pub(in crate::window) fn new_mux_tab_remote_at(&mut self, host: &str, session: &str) {
        let id = self.alloc_tab_id();
        let (cols, rows) = self.focused_grid_size();
        let scrollback = self
            .config
            .scrollback_lines
            .unwrap_or(winter_emulator::MAX_SCROLLBACK);
        match Terminal::new_mux_remote(host, cols.max(1), rows.max(1), session, scrollback) {
            Ok(terminal) => {
                self.notify(WindowNotice::AttachedRemote(HostSession {
                    host: host.to_string(),
                    session: session.to_string(),
                }));
                self.push_new_tab(id, terminal);
            }
            Err(e) => self.notify(WindowNotice::SshFailed(Failure {
                error: e.to_string(),
                what: host.to_string(),
            })),
        }
    }

    /// Install an already-spawned terminal as a new tab beside the focused
    /// one and show it. Shared by every way a terminal tab is opened so all of
    /// them get the same bookkeeping: mode default, tile repositioning,
    /// resize, and title update.
    pub(in crate::window) fn push_new_tab(&mut self, id: TabId, terminal: Terminal) {
        self.open_tabs.insert_terminal(id, terminal);
        self.layout_mut().add_tab(id);
        self.after_tab_change();
    }

    /// The grid a new tab in the focused pane starts at, before
    /// [`Self::resize_all_panes`] fixes the exact size once it is placed.
    pub(in crate::window) fn focused_grid_size(&self) -> (usize, usize) {
        let focused = self.layout().focused();
        if let Some((_, rect)) = self.pane_rects().into_iter().find(|(id, _)| *id == focused)
            && let Some(renderer) = &self.renderer
        {
            return renderer.grid_size_for(Self::layout_rect_to_pane(rect));
        }
        self.renderer
            .as_ref()
            .map(|r| r.grid_size())
            .unwrap_or((DEFAULT_COLS as usize, DEFAULT_ROWS as usize))
    }

    // --------------------------------------------------------------------
    // Switching
    // --------------------------------------------------------------------

    /// Show `pane` as a deliberate selection, wherever it is, ending any
    /// recency walk.
    pub(in crate::window) fn show_tab(&mut self, tab: TabId) {
        if !self.set_focus(tab) {
            return;
        }
        self.tabs.recent_walk = None;
        self.after_tab_change();
    }

    /// Show the most recently shown terminal of the focused pane, for the way
    /// back from an editor tab to the shell it was opened from. A terminal that
    /// is already showing stays showing; a pane with none gets a new one,
    /// started in the directory its editor is looking at.
    pub(in crate::window) fn reveal_recent_terminal(&mut self) {
        let focused = self.layout().focused();
        let terminal = self
            .layout()
            .recent_in_pane(focused)
            .into_iter()
            .find(|tab| self.open_tabs.is_terminal(tab) && !self.open_tabs.is_page(tab));
        match terminal {
            Some(tab) => self.show_tab(tab),
            None => self.new_tab(),
        }
    }

    /// Show the tab at strip position `index` (0-based) of the focused pane.
    pub(in crate::window) fn switch_tab(&mut self, index: usize) {
        let members = self.layout().tabs_in_pane(self.layout().focused());
        if let Some(&pane) = members.get(index) {
            self.show_tab(pane);
        }
    }

    /// Show the next (`forward`) or previous tab of the focused pane by
    /// strip position, without wrapping around.
    pub(in crate::window) fn cycle_tab(&mut self, forward: bool) {
        if self.layout_mut().cycle_tab(forward) {
            self.tabs.recent_walk = None;
            self.after_tab_change();
        }
    }

    /// Show the next (`forward`) or previous tab of the focused pane that is
    /// of the focused tab's kind, without wrapping around: terminal to terminal,
    /// text editor to text editor, a listing to a listing.
    pub(in crate::window) fn cycle_tab_of_kind(&mut self, forward: bool) {
        let focused = self.layout().focused();
        let kind = self.tab_kind(focused);
        let members = self.layout().tabs_in_pane(focused);
        let Some(at) = members.iter().position(|tab| *tab == focused) else {
            return;
        };
        let same = |tab: &&TabId| self.tab_kind(**tab) == kind;
        let next = match forward {
            true => members[at + 1..].iter().find(same),
            false => members[..at].iter().rev().find(same),
        }
        .copied();
        if let Some(tab) = next {
            self.show_tab(tab);
        }
    }

    /// What kind of tab `tab` is: the kind of its page or editor, or `None`
    /// for a terminal.
    fn tab_kind(&self, tab: TabId) -> Option<EditorKind> {
        self.open_tabs.page(&tab).map(|slot| slot.kind)
    }

    /// Step through the focused pane's tabs in most-recently-shown order:
    /// `back` steps to the one used before, further back in the usage history
    /// (Previous Recently Used Tab), otherwise forward toward the more recently
    /// shown (Next), stopping at either end rather than wrapping around. The
    /// order is held still across consecutive calls (a "walk") so the user can
    /// step back and forth through usage history; the next deliberate switch
    /// ends the walk.
    pub(in crate::window) fn recently_used_tab(&mut self, back: bool) {
        self.walk_recent_tabs(back, false);
    }

    /// The same, through only the tabs of the focused tab's kind: terminal to
    /// terminal, text editor to text editor, a listing to a listing.
    pub(in crate::window) fn recently_used_tab_of_kind(&mut self, back: bool) {
        self.walk_recent_tabs(back, true);
    }

    /// Step the walk through the focused pane's recency order, `of_kind`
    /// keeping to the focused tab's kind. A walk of the other sort, or one
    /// the focus has left (a click, a jump back), starts over.
    fn walk_recent_tabs(&mut self, back: bool, of_kind: bool) {
        let focused = self.layout().focused();
        let walk = match self.tabs.recent_walk.take() {
            Some(walk) if walk.of_kind == of_kind && walk.order.get(walk.at) == Some(&focused) => {
                walk
            }
            _ => {
                let kind = self.tab_kind(focused);
                let order = self
                    .layout()
                    .recent_in_pane(focused)
                    .into_iter()
                    .filter(|tab| !of_kind || self.tab_kind(*tab) == kind)
                    .collect();
                RecentWalk {
                    at: 0,
                    of_kind,
                    order,
                }
            }
        };
        let count = walk.order.len();
        if count <= 1 {
            return;
        }
        // At either end the walk stays where it is.
        let at = match back {
            true => (walk.at + 1).min(count - 1),
            false => walk.at.saturating_sub(1),
        };
        if at == walk.at {
            self.tabs.recent_walk = Some(walk);
            return;
        }
        let tab = walk.order[at];
        self.set_focus(tab);
        self.tabs.recent_walk = Some(RecentWalk { at, ..walk });
        self.after_tab_change();
    }

    /// Tell each page, editor, and view that came into sight or went out of
    /// it since the last frame (see [`Page::on_shown`] and
    /// [`Page::on_hidden`]), and carry out what being shown asks: shown means
    /// visible on screen, the front tab of a pane laid out or the view a
    /// shown panel shows. A buffer is shown while any tab of it is. Called
    /// once a frame.
    ///
    /// [`Page::on_shown`]: winter_model::editor::Page::on_shown
    /// [`Page::on_hidden`]: winter_model::editor::Page::on_hidden
    pub(in crate::window) fn sync_shown(&mut self) {
        let viewport = self.viewport_rect();
        let now: HashMap<Owner, TabId> = self
            .layout()
            .panes(viewport)
            .into_iter()
            .filter_map(|area| Some((self.shown_key(area.active)?, area.active)))
            .collect();
        let was = std::mem::replace(&mut self.tabs.shown, now.clone());
        let gone = was
            .iter()
            .filter(|(key, _)| !now.contains_key(key))
            .map(|(key, tab)| (*key, *tab, false));
        let came = now
            .iter()
            .filter(|(key, _)| !was.contains_key(key))
            .map(|(key, tab)| (*key, *tab, true));
        let told: Vec<(Owner, TabId, bool)> = gone.chain(came).collect();
        let instant = Instant::now();
        let hidden: Vec<(TabId, bool)> =
            told.iter().map(|(_, tab, shown)| (*tab, *shown)).collect();
        self.note_hidden(&hidden, instant);
        self.seed_hidden_idle_tabs(instant);
        // Told by what it is, not by the tab: a buffer buried since the last
        // frame has no tab, and hears it is not shown all the same.
        for (owner, _, shown) in told {
            let Some(slot) = self.open_tabs.owner_page_mut(owner) else {
                continue;
            };
            match shown {
                true => {
                    let outcome = slot.page.on_shown();
                    self.act_on_owner_outcome(owner, outcome);
                }
                false => slot.page.on_hidden(),
            }
        }
    }

    /// Whether `tab`, or the buffer it shows, was shown at the last frame.
    pub(in crate::window) fn is_shown(&self, tab: TabId) -> bool {
        self.shown_key(tab)
            .is_some_and(|key| self.tabs.shown.contains_key(&key))
    }

    /// What telling `tab` it is shown reaches: its buffer, or the page or
    /// view itself; `None` for a terminal, which is told nothing.
    fn shown_key(&self, tab: TabId) -> Option<Owner> {
        self.open_tabs
            .owner_of(&tab)
            .filter(|_| !self.open_tabs.is_terminal(&tab))
    }

    /// Move the focused tab one place along its strip.
    pub(in crate::window) fn move_tab(&mut self, forward: bool) {
        if self.layout_mut().move_tab(forward) {
            self.dirty = true;
        }
    }

    /// Move `pane` to where `target` sits on its strip or across panes.
    pub(in crate::window) fn move_tab_to(&mut self, tab: TabId, target: TabId) {
        if self.layout_mut().move_tab_to(tab, target) {
            self.merge_views_in_pane(tab);
            self.after_tab_change();
        }
    }

    /// Put `tab` where `gone` sits, in its pane and its place on the strip,
    /// and close `gone`: a page moving to a sibling page in the same tab.
    /// Nothing happens where they are one tab, or `gone` has closed already.
    pub(in crate::window) fn take_place_of(&mut self, tab: TabId, gone: TabId) {
        if tab == gone || !self.layout().members().contains(&gone) {
            return;
        }
        self.move_tab_to(tab, gone);
        self.close_tab_now(gone, Closing::Keep);
        self.show_tab(tab);
    }

    /// Move `tab` into the pane holding `target_pane_tab`, at the end of that pane.
    pub(in crate::window) fn move_tab_to_pane(&mut self, tab: TabId, target_pane_tab: TabId) {
        if self.layout_mut().move_tab_to_pane(tab, target_pane_tab) {
            self.merge_views_in_pane(tab);
            self.after_tab_change();
        }
    }

    /// A pane never has two tabs on one buffer: where `tab` has just come into
    /// a pane already showing its buffer, `tab` closes and the tab that was
    /// there takes the focus.
    fn merge_views_in_pane(&mut self, tab: TabId) {
        let pane = self.layout().tabs_in_pane(tab);
        let there = self
            .open_tabs
            .views_of(&tab)
            .into_iter()
            .find(|view| *view != tab && pane.contains(view));
        if let Some(there) = there {
            self.close_tab_now(tab, Closing::Keep);
            self.show_tab(there);
        }
    }

    /// Split `target_pane_tab`'s pane to make `tab` a new pane in `direction`.
    pub(in crate::window) fn split_tab_to_new_pane(
        &mut self,
        tab: TabId,
        target_pane_tab: TabId,
        direction: FocusDir,
    ) {
        if self
            .layout_mut()
            .split_tab_to_new_pane(tab, target_pane_tab, direction)
        {
            self.after_tab_change();
        }
    }

    /// Move the focused tab into the neighbouring pane in the given direction.
    /// If there is no pane in that direction, make that tab become the new pane.
    pub(in crate::window) fn move_tab_in_direction(&mut self, direction: FocusDir) {
        if self.layout().is_zoomed() {
            return;
        }
        let viewport = self.viewport_rect();
        let focused = self.layout().focused();
        if let Some(target) = self.layout().pane_in_direction(direction, viewport) {
            self.move_tab_to_pane(focused, target);
        } else if self.layout_mut().move_tab_to_new_pane(focused, direction) {
            self.after_tab_change();
        }
    }

    // --------------------------------------------------------------------
    // Closing
    // --------------------------------------------------------------------

    /// Close one tab. Closing the last tab of the window asks for the app to
    /// exit instead.
    ///
    /// Unwritten edits in an editor tab are asked about first, and the tab
    /// closes on the answer rather than here.
    pub(in crate::window) fn close_tab(&mut self, tab: TabId) {
        // A panel's view never closes: closing it hides its panel.
        if let Some(panel) = self.layout().panel_of(tab) {
            self.layout_mut().hide_panel(panel);
            self.after_tab_change();
            return;
        }
        if self.ask_before_closing_tab(tab) {
            return;
        }
        self.close_tab_now(tab, Closing::Keep);
    }

    /// Close every other tab in the pane holding `keep`, leaving that tab.
    pub(in crate::window) fn close_other_tabs(&mut self, keep: TabId) {
        if self.ask_before_closing_other_tabs(keep) {
            return;
        }
        self.close_other_tabs_now(keep);
    }

    /// The same, once the question has been answered or there was none.
    pub(in crate::window) fn close_other_tabs_now(&mut self, keep: TabId) {
        let others: Vec<TabId> = self
            .layout()
            .tabs_in_pane(keep)
            .into_iter()
            .filter(|tab| *tab != keep)
            .collect();
        for tab in others {
            self.close_tab_now(tab, Closing::Keep);
        }
    }

    /// Close every tab to the left of `current` in its pane.
    pub(in crate::window) fn close_tabs_to_left(&mut self, current: TabId) {
        if self.ask_before_closing_tabs_to_left(current) {
            return;
        }
        self.close_tabs_to_left_now(current);
    }

    /// The same, once the question has been answered or there was none.
    pub(in crate::window) fn close_tabs_to_left_now(&mut self, current: TabId) {
        let tabs = self.layout().tabs_in_pane(current);
        let Some(pos) = tabs.iter().position(|&tab| tab == current) else {
            return;
        };
        let to_close: Vec<TabId> = tabs[..pos].to_vec();
        for tab in to_close {
            self.close_tab_now(tab, Closing::Keep);
        }
    }

    /// Close every tab to the right of `current` in its pane.
    pub(in crate::window) fn close_tabs_to_right(&mut self, current: TabId) {
        if self.ask_before_closing_tabs_to_right(current) {
            return;
        }
        self.close_tabs_to_right_now(current);
    }

    /// The same, once the question has been answered or there was none.
    pub(in crate::window) fn close_tabs_to_right_now(&mut self, current: TabId) {
        let tabs = self.layout().tabs_in_pane(current);
        let Some(pos) = tabs.iter().position(|&tab| tab == current) else {
            return;
        };
        let to_close: Vec<TabId> = tabs[pos + 1..].to_vec();
        for tab in to_close {
            self.close_tab_now(tab, Closing::Keep);
        }
    }

    /// Close every tab in `focused`'s pane whose file or folder was deleted.
    pub(in crate::window) fn close_deleted_files_in_pane(&mut self, focused: TabId) {
        self.close_deleted_files(self.layout().tabs_in_pane(focused));
    }

    /// Close every tab in the window whose file or folder was deleted.
    pub(in crate::window) fn close_deleted_files_in_all_panes(&mut self) {
        self.close_deleted_files(self.layout().members());
    }

    /// Close those of `tabs` whose file or folder was deleted, and say how
    /// many. One with unsaved edits or work under way stays, its text maybe
    /// the only copy left, and so does the window's last tab, whose closing
    /// would quit Winter.
    fn close_deleted_files(&mut self, tabs: Vec<TabId>) {
        let focused = self.layout().focused();
        let mut deleted: Vec<TabId> = tabs
            .into_iter()
            .filter(|tab| self.is_deleted_on_disk(*tab))
            .collect();
        // Where every tab would go, the one in use is the one left.
        deleted.sort_by_key(|tab| *tab == focused);
        let mut done = DeletedFilesClosed::default();
        for tab in deleted {
            if self.has_work_to_lose(tab) || self.layout().members().len() <= 1 {
                done.kept += 1;
            } else {
                self.close_tab_now(tab, Closing::Keep);
                done.closed += 1;
            }
        }
        self.notify(WindowNotice::ClosedDeletedFiles(done));
    }

    /// Whether the file or folder `tab` shows was on disk and has gone.
    fn is_deleted_on_disk(&self, tab: TabId) -> bool {
        self.open_tabs.page(&tab).is_some_and(|slot| {
            slot.page
                .as_editor()
                .is_some_and(|editor| editor.is_deleted_on_disk())
        })
    }

    /// Whether `tab`'s editor holds unsaved edits or work under way.
    fn has_work_to_lose(&self, tab: TabId) -> bool {
        self.open_tabs.page(&tab).is_some_and(|slot| {
            slot.page
                .as_editor()
                .is_some_and(|editor| editor.is_dirty() || editor.has_work_in_flight())
        })
    }

    /// Close one tab without asking: an editor's buffer is buried, or killed
    /// with `Closing::Forget`, and a terminal's shell ends. A pane left with no
    /// tabs merges back into its sibling.
    pub(in crate::window) fn close_tab_now(&mut self, tab: TabId, closing: Closing) {
        if self.is_floating_terminal(tab) {
            self.close_floating_tab(tab, closing);
            return;
        }
        if self.layout().region_of(tab) != Some(Region::Main) {
            return;
        }
        if self.layout().members().len() <= 1 {
            self.runtime.exit.requested = true;
            return;
        }
        let pane_gone = self.layout().tabs_in_pane(tab).len() <= 1;
        self.remember_closed(tab, closing);
        let commit_repo = self.open_tabs.page(&tab).and_then(|slot| {
            slot.page
                .as_editor()
                .and_then(|editor| editor.returns_to_git())
        });
        match self.buries(tab, closing) {
            true => self.bury_tab(tab),
            false => self.drop_tab_state(tab),
        }
        self.layout_mut().close(tab);
        if pane_gone {
            // Rebalance the remaining panes so they stay evenly spaced,
            // without reshaping the tree.
            self.layout_mut().balance();
        }
        self.after_tab_change();
        if let Some(companion) = self.host.commit_companions.remove(&tab) {
            self.close_tab_now(companion, Closing::Forget);
        }
        if let Some(repo) = commit_repo {
            self.focus_or_open_git_editor(repo);
        }
        // Extensions hear of the file closed at once.
        self.watch_for_extensions();
    }

    /// Keep tab `tab`, about to close as `closing` says, to reopen: a tab
    /// buried, or another terminal by its directory. An editor forgotten has
    /// nothing to come back to.
    fn remember_closed(&mut self, tab: TabId, closing: Closing) {
        let buried = self
            .open_tabs
            .buffer_of(&tab)
            .filter(|_| self.buries(tab, closing));
        let closed = match (buried, self.open_tabs.terminal(&tab)) {
            (Some(buffer), _) => ClosedTab::Buried(buffer),
            (None, Some(terminal)) => ClosedTab::Terminal(terminal.cwd()),
            (None, None) => return,
        };
        self.tabs.closed.retain(|kept| *kept != closed);
        self.tabs.closed.push(closed);
        let over = self.tabs.closed.len().saturating_sub(CLOSED_KEPT);
        self.tabs.closed.drain(..over);
    }

    /// Forget everything kept about one tab, and the buffer it showed when
    /// no other tab shows it: a page with its tab, a buffer let go of.
    /// Another view of the buffer keeps it, its work going on.
    pub(in crate::window) fn drop_tab_state(&mut self, tab: TabId) {
        self.host
            .commit_companions
            .retain(|_, companion| *companion != tab);
        self.hide_tab_state(tab);
        if self.host.token_inspect == Some(tab) {
            self.host.token_inspect = None;
        }
        // Rebuilt on the next tick in any case, but a tab given the id in
        // between would wear the spinner.
        self.busy.since.remove(&tab);
        self.busy.spinning.remove(&tab);
        let owner = self.open_tabs.owner_of(&tab);
        if let Some(Owner::Page(page)) = owner {
            self.host.jobs.cancel_for(Owner::Page(page));
            self.tabs.labels.remove(&Owner::Page(page));
        }
        let buffer = owner.and_then(|owner| match owner {
            Owner::Buffer(buffer) => Some(buffer),
            Owner::Page(_) => None,
        });
        if let (Some(buffer), Some(released)) = (buffer, self.open_tabs.remove(&tab)) {
            self.forget_released(buffer, released);
        }
    }

    /// Forget every record kept about buffer `buffer`, just let go of as
    /// `released`: its jobs, its build, its name, its terminal's pictures
    /// and agent, and the editor told it is over.
    pub(in crate::window) fn forget_released(&mut self, buffer: BufferId, released: Released) {
        let owner = Owner::Buffer(buffer);
        self.host.jobs.cancel_for(owner);
        self.tabs.labels.remove(&owner);
        // Whatever kind it was: a record kept by its id outlives it otherwise.
        self.host.compile.forget(buffer);
        self.forget_build_problems(buffer);
        match released {
            Released::Editor(mut held) => held.editor.get_mut().on_closed(),
            Released::Terminal(held) => {
                end_terminal_session(&held.terminal);
                self.retain_image_blocks(|img| img.terminal != buffer);
                self.tabs.agents.forget(buffer);
                if self
                    .term
                    .error_walk
                    .as_ref()
                    .is_some_and(|walk| walk.is_in(buffer))
                {
                    self.term.error_walk = None;
                }
            }
        }
    }

    /// Every tab id a record of the window holds, with the record's name:
    /// what closing a tab has to clear. Each record kept per tab, wherever
    /// its module keeps it, is listed here, so a test can find one a close
    /// path left behind. A record about a buffer is in
    /// [`Self::held_buffer_ids`] instead.
    #[cfg(test)]
    pub(in crate::window) fn held_tab_ids(&self) -> Vec<(&'static str, TabId)> {
        let mut held: Vec<(&'static str, TabId)> = Vec::new();
        let mut add = |record: &'static str, tabs: Vec<TabId>| {
            held.extend(tabs.into_iter().map(|tab| (record, tab)))
        };
        let page = |owner: &Owner| match owner {
            Owner::Page(tab) => Some(*tab),
            Owner::Buffer(_) => None,
        };
        add(
            "page",
            self.open_tabs.pages().map(|(tab, _)| *tab).collect(),
        );
        add("label", self.tabs.labels.keys().filter_map(page).collect());
        add(
            "job",
            self.host.jobs.owners().iter().filter_map(page).collect(),
        );
        add(
            "hidden since",
            self.tabs.hidden_since.keys().copied().collect(),
        );
        add("vim", self.vim.tabs.keys().copied().collect());
        add(
            "commit message",
            self.host.commit_companions.keys().copied().collect(),
        );
        add(
            "commit companion",
            self.host.commit_companions.values().copied().collect(),
        );
        add(
            "busy",
            self.busy
                .since
                .keys()
                .chain(&self.busy.spinning)
                .copied()
                .collect(),
        );
        add(
            "skim",
            self.term.skim_origin.iter().map(|(tab, _)| *tab).collect(),
        );
        add(
            "token inspector",
            self.host.token_inspect.into_iter().collect(),
        );
        add(
            "editor cursor",
            self.host
                .editor_cursor
                .iter()
                .map(|cursor| cursor.tab)
                .collect(),
        );
        add(
            "selection",
            self.term
                .selection
                .span
                .iter()
                .map(|span| span.tab)
                .collect(),
        );
        add(
            "search",
            self.term
                .search
                .debounce
                .iter()
                .map(|(_, tab)| *tab)
                .chain(self.term.search.tab)
                .collect(),
        );
        add(
            "prompt",
            self.host
                .prompts
                .debounce
                .iter()
                .map(|(_, tab)| *tab)
                .collect(),
        );
        held
    }

    /// Every buffer id a record of the window holds, with the record's
    /// name: what killing a buffer has to clear, and what burying it keeps.
    #[cfg(test)]
    pub(in crate::window) fn held_buffer_ids(&self) -> Vec<(&'static str, BufferId)> {
        let mut held: Vec<(&'static str, BufferId)> = Vec::new();
        let mut add = |record: &'static str, buffers: Vec<BufferId>| {
            held.extend(buffers.into_iter().map(|buffer| (record, buffer)))
        };
        let buffer = |owner: &Owner| match owner {
            Owner::Buffer(buffer) => Some(*buffer),
            Owner::Page(_) => None,
        };
        add(
            "label",
            self.tabs.labels.keys().filter_map(buffer).collect(),
        );
        add(
            "job",
            self.host.jobs.owners().iter().filter_map(buffer).collect(),
        );
        add("build", self.host.compile.buffers());
        add("agent state", self.tabs.agents.terminals());
        add("background", self.busy.background.keys().copied().collect());
        add(
            "image block",
            self.term
                .image_blocks
                .iter()
                .map(|block| block.terminal)
                .collect(),
        );
        held
    }

    /// Every record naming a tab or a buffer that is gone, as `record: id`:
    /// a tab in no pane, in no workspace put aside, and not a Floating
    /// Terminal's; a buffer neither shown nor buried. A buried buffer has no
    /// tab, so a tab record of one is stale.
    #[cfg(test)]
    pub(in crate::window) fn stale_records(&self) -> Vec<String> {
        let parked = self.parked_tabs();
        let tabs = self
            .held_tab_ids()
            .into_iter()
            .filter(|(_, tab)| {
                !self.layout().contains(*tab)
                    && !parked.contains(tab)
                    && !self.is_floating_terminal(*tab)
            })
            .map(|(record, tab)| format!("{record}: {tab:?}"));
        let buffers = self
            .stale_buffer_ids()
            .into_iter()
            .map(|(record, buffer)| format!("{record}: {buffer:?}"));
        tabs.chain(buffers).collect()
    }

    /// The buffer ids [`Self::held_buffer_ids`] holds for buffers that are
    /// gone: neither shown nor buried.
    #[cfg(test)]
    pub(in crate::window) fn stale_buffer_ids(&self) -> Vec<(&'static str, BufferId)> {
        self.held_buffer_ids()
            .into_iter()
            .filter(|(_, buffer)| {
                self.open_tabs.terminal_of(*buffer).is_none()
                    && self.open_tabs.buffer_page(*buffer).is_none()
            })
            .collect()
    }

    /// Bury tab `tab`, which is leaving its pane: what a pane kept about the
    /// tab goes; an editor's buffer, a terminal's program, its jobs, and its
    /// name stay. A buried terminal says where it went, as nothing shows it.
    pub(in crate::window) fn bury_tab(&mut self, tab: TabId) {
        self.hide_tab_state(tab);
        let terminal = self.open_tabs.terminal(&tab).is_some();
        let name = terminal.then(|| self.tab_full_name(tab));
        self.open_tabs.bury(tab);
        if let Some(name) = name {
            self.notify(WindowNotice::Buried(name));
        }
    }

    /// Forget what is kept about a tab while a pane shows it, leaving its
    /// buffer, its jobs, and its name.
    fn hide_tab_state(&mut self, tab: TabId) {
        self.drop_popup_of(tab);
        self.tabs.hidden_since.remove(&tab);
        if self
            .term
            .search
            .debounce
            .as_ref()
            .is_some_and(|(_, t)| *t == tab)
        {
            self.term.search.debounce = None;
        }
        if self.term.search.tab == Some(tab) {
            self.dismiss_search();
        }
        if self.host.prompts.debounce.is_some_and(|(_, t)| t == tab) {
            self.host.prompts.debounce = None;
        }
        if self.term.skim_origin.is_some_and(|(t, _)| t == tab) {
            self.term.skim_origin = None;
        }
        if self
            .host
            .editor_cursor
            .as_ref()
            .is_some_and(|c| c.tab == tab)
        {
            self.stop_editor_cursor();
        }
        self.vim.tabs.remove(&tab);
        if self
            .term
            .selection
            .span
            .as_ref()
            .is_some_and(|s| s.tab == tab)
        {
            self.term.selection.span = None;
        }
    }

    // --------------------------------------------------------------------
    // Mux
    // --------------------------------------------------------------------

    /// Spawn a named session on the mux server at `path`, running
    /// `command` (or the default shell) in `cwd`, then open a tab attached
    /// to it. The spawn is confirmed with a bounded wait (the server answers
    /// on its poll cycle) before attaching, so failures surface as notices
    /// instead of a tab pointing at a session that never existed.
    pub(in crate::window) fn spawn_mux_tab_at(
        &mut self,
        path: &str,
        name: &str,
        command: Option<&str>,
        cwd: Option<&str>,
        focused: TabId,
    ) {
        let mut client = match winter_mux::client::MuxClient::connect(path) {
            Ok(client) => client,
            Err(_) => {
                self.notify(WindowNotice::MuxUnreachable);
                return;
            }
        };
        // Size the session to the focused pane so the first frame fits.
        let (cols, rows) = self
            .open_tabs
            .terminal(&focused)
            .map(|terminal| {
                (
                    terminal.grid().cols().max(1) as u16,
                    terminal.grid().rows().max(1) as u16,
                )
            })
            .unwrap_or((80, 24));
        let spawn = winter_mux::protocol::Spawn {
            cols,
            command: command.map(str::to_string),
            cwd: cwd.map(str::to_string),
            env: winter_terminal::session::program_env(winter_terminal::session::Reach::AnyWindow),
            rows,
            session: name.to_string(),
        };
        match client.spawn_confirmed(spawn, std::time::Duration::from_millis(200)) {
            Ok((cols, rows)) => {
                self.new_mux_tab_at(path, name);
                self.notify(WindowNotice::MuxStarted(MuxStarted {
                    cols,
                    command: command.map(str::to_string),
                    name: name.to_string(),
                    rows,
                }));
            }
            Err(message) => self.notify(WindowNotice::MuxFailed(message.to_string())),
        }
    }

    // --------------------------------------------------------------------
    // Relayout
    // --------------------------------------------------------------------

    /// Re-lay-out panes after a change to the reserved top-tabbar or status-bar
    /// rows (menu style, status-bar visibility), and request a redraw.
    pub(in crate::window) fn relayout_tabbar(&mut self) {
        if self.renderer.is_some() {
            self.resize_all_panes();
        }
        self.dirty = true;
    }

    /// Bring everything that depends on which tabs are shown up to date after
    /// one was opened, shown, or closed.
    pub(in crate::window) fn after_tab_change(&mut self) {
        self.bury_idle_tabs(Instant::now());
        self.retire_launchers();
        self.term.selection.span = self
            .term
            .selection
            .span
            .take()
            .filter(|s| self.layout().shown_tabs().contains(&s.tab));
        self.close_menu();
        if self.renderer.is_some() {
            self.resize_all_panes();
        }
        self.dirty = true;
        self.update_window_title();
        // A terminal opened, closed, or moved shows in the Agents view.
        self.sync_live_views();
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::test_support::*;
    use std::time::{Duration, Instant};
    use winter_model::editor::{EditorOutcome, Nav};
    use winter_model::input::Key;
    use winter_model::paint::Frame;

    #[test]
    fn test_burying_a_terminal_says_where_it_went() {
        // Regression: looked for after it had left its tab, it was never
        // found, and an agent's terminal vanished without a word.
        let (mut app, tab) = app_pane_and_id();
        app.bury_tab(tab);
        let said = app.parts.notice_text().map(str::to_string);
        assert!(said.is_some_and(|said| said.contains("buried")));
    }

    #[test]
    fn test_a_terminal_s_search_shows_over_it_alone_and_goes_with_its_tab() {
        let (mut app, tab) = app_pane_and_id();
        app.term.search.query = Some("needle".to_string());
        app.term.search.tab = Some(tab);
        assert!(app.shown_search().is_some());
        app.term.search.tab = Some(TabId(u64::MAX));
        assert!(app.shown_search().is_none(), "another terminal's");
        app.term.search.tab = Some(tab);
        app.bury_tab(tab);
        assert_eq!(app.term.search.query, None, "gone with its tab");
    }

    /// An editor of a file, deleted or not, with edits not saved when
    /// `dirty`.
    struct OnFile {
        deleted: bool,
        dirty: bool,
    }

    impl winter_model::editor::Page for OnFile {
        fn on_shown(&mut self) -> EditorOutcome {
            EditorOutcome::Consumed
        }

        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "file".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::default()
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }
    }

    impl winter_model::editor::Editor for OnFile {
        fn is_deleted_on_disk(&self) -> bool {
            self.deleted
        }

        fn is_dirty(&self) -> bool {
            self.dirty
        }
    }

    /// Open a text tab on a file in the focused pane.
    fn open_file_tab(app: &mut App, deleted: bool, dirty: bool) -> TabId {
        app.show_editor(EditorKind::Text, Box::new(OnFile { deleted, dirty }))
    }

    #[test]
    fn test_closing_deleted_files_keeps_unsaved_edits_and_files_still_there() {
        let mut app = App::new();
        let here = open_file_tab(&mut app, false, false);
        let gone = open_file_tab(&mut app, true, false);
        let unsaved = open_file_tab(&mut app, true, true);
        app.close_deleted_files_in_pane(unsaved);
        assert!(!app.layout().contains(gone), "deleted, nothing to lose");
        assert!(app.layout().contains(unsaved), "its text may be the last");
        assert!(app.layout().contains(here), "still on disk");
        let said = app.parts.notice_text().expect("said").to_string();
        assert!(
            said.contains("closed 1 tab ") && said.contains("kept 1"),
            "{said}"
        );
        assert!(app.stale_records().is_empty(), "nothing left behind");
    }

    #[test]
    fn test_closing_deleted_files_in_a_pane_leaves_the_other_panes() {
        let mut app = App::new();
        let stays = open_file_tab(&mut app, false, false);
        let other = open_file_tab(&mut app, true, false);
        let gone = open_file_tab(&mut app, true, false);
        app.split_tab_to_new_pane(other, stays, FocusDir::Right);
        app.close_deleted_files_in_pane(stays);
        assert!(!app.layout().contains(gone), "in the pane");
        assert!(app.layout().contains(other), "in another pane");
        app.close_deleted_files_in_all_panes();
        assert!(!app.layout().contains(other), "in every pane");
        assert!(app.layout().contains(stays));
    }

    #[test]
    fn test_closing_deleted_files_never_quits_the_window() {
        let mut app = App::new();
        let first = open_file_tab(&mut app, true, false);
        let last = open_file_tab(&mut app, true, false);
        for tab in app.layout().members() {
            if tab != first && tab != last {
                app.close_tab_now(tab, Closing::Keep);
            }
        }
        app.switch_to_tab(first);
        app.close_deleted_files_in_all_panes();
        assert_eq!(
            app.layout().members(),
            vec![first],
            "the one in use is left"
        );
        assert!(!app.runtime.exit.requested, "Winter goes on");
    }

    #[test]
    fn test_a_closed_tab_leaves_nothing_kept_about_it_behind() {
        // What the window keeps per tab sits in maps of its own, each owned
        // by the module that uses it; one left out of the prune on close
        // grows with every tab opened and closed, and a later tab given the
        // same id would inherit it.
        let mut app = App::new();
        let dir = std::env::temp_dir();
        let tab = app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir.clone())),
        );
        let message = app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(dir)),
        );
        let owner = app.open_tabs.owner_of(&tab).expect("an editor");
        let Owner::Buffer(buffer) = owner else {
            panic!("a directory is a buffer");
        };
        app.tabs.set_name(owner, Some("named".to_string()));
        app.vim.tab_mut(tab);
        app.host.compile.newest = Some(buffer);
        app.host.token_inspect = Some(tab);
        app.host.commit_companions.insert(message, tab);

        app.drop_tab_state(tab);

        assert!(!app.open_tabs.is_page(&tab), "the tab");
        assert_eq!(app.tabs.name(owner), None, "its name");
        assert!(!app.vim.tabs.contains_key(&tab), "its Vim state");
        assert_eq!(app.host.compile.newest, None, "its build");
        assert_eq!(app.host.token_inspect, None, "the inspector on it");
        assert!(
            app.host.commit_companions.is_empty(),
            "the commit it went with"
        );
    }

    /// Give `tab` something in every per-tab record a test can fill without
    /// a GPU: what each close path must clear.
    fn mark_everything(app: &mut App, tab: TabId) {
        let owner = app.open_tabs.owner_of(&tab).expect("an open tab");
        let buffer = app.open_tabs.buffer_of(&tab).expect("a buffer");
        app.tabs.set_name(owner, Some("named".to_string()));
        app.vim.tab_mut(tab);
        app.host.compile.newest = Some(buffer);
        app.host.token_inspect = Some(tab);
        app.busy.since.insert(tab, Instant::now());
        app.busy.spinning.insert(tab);
        app.term.skim_origin = Some((tab, (0, 0)));
        app.term.search.debounce = Some((Instant::now(), tab));
        app.host.prompts.debounce = Some((Instant::now(), tab));
        app.term.image_blocks.push(crate::window::ImageBlock {
            abs_row: 0,
            block_index: 0,
            closed: false,
            content: winter_model::picture::Content::Raster(std::sync::Arc::from(&[][..])),
            drawn: None,
            id: tab.0,
            max_rows: 1,
            natural: None,
            segment_index: 0,
            terminal: buffer,
        });
        app.host.jobs.spawn(
            owner,
            winter_model::editor::JobRequest::Command(winter_model::editor::CommandRequest {
                args: vec!["5".to_string()],
                cwd: std::env::temp_dir(),
                env: Vec::new(),
                id: 0,
                program: "sleep".to_string(),
                stdin: None,
                tag: "test",
            }),
        );
    }

    #[test]
    fn test_no_close_path_leaves_a_record_naming_a_tab_that_is_gone() {
        // Each record kept per tab sits in a map of its own module's, and the
        // close paths had drifted: one forgot the commit companions, another
        // the jobs. Every path is run here over tabs that hold something in
        // every record, and nothing may still name a tab that is gone.
        let mut app = App::new();
        let first = app.layout().focused();
        app.open_tabs.insert_terminal(first, idle_terminal());
        let mut opened = Vec::new();
        for _ in 0..5 {
            app.split_pane_with_terminal(winter_model::layout::Direction::Vertical);
            opened.push(app.layout().focused());
        }
        for tab in std::iter::once(first).chain(opened.iter().copied()) {
            mark_everything(&mut app, tab);
        }
        app.host.commit_companions.insert(opened[0], opened[1]);

        app.close_tab_now(opened[0], Closing::Forget);
        assert_eq!(app.stale_records(), Vec::<String>::new(), "closing a tab");
        app.close_pane_now(opened[2]);
        assert_eq!(app.stale_records(), Vec::<String>::new(), "closing a pane");
        app.close_tab_now(opened[3], Closing::Keep);
        assert_eq!(
            app.stale_records(),
            Vec::<String>::new(),
            "closing a tab to keep"
        );
        app.close_other_panes_now(first);
        assert_eq!(
            app.stale_records(),
            Vec::<String>::new(),
            "closing the other panes"
        );
        let first = app.open_tabs.owner_of(&first).expect("the last tab");
        app.host.jobs.cancel_for(first);
    }

    #[test]
    fn test_revealing_a_terminal_in_a_pane_without_one_opens_one() {
        // A pane holding only editors used to answer with a notice, which left
        // the key doing nothing where a shell was most wanted.
        let mut app = App::new();
        let editor = app.show_editor(
            crate::window::editor::EditorKind::Dir,
            Box::new(winter_dir::DirEditor::new(std::env::temp_dir())),
        );
        assert!(!app.open_tabs.is_terminal(&app.layout().focused()));

        app.reveal_recent_terminal();
        let shown = app.layout().focused();
        assert_ne!(shown, editor);
        assert!(
            app.open_tabs.is_terminal(&shown),
            "a new terminal is showing"
        );
        assert!(
            app.layout().tabs_in_pane(shown).contains(&editor),
            "in the same pane as the editor"
        );
    }

    #[test]
    fn test_closing_a_tab_forgets_everything_kept_under_its_id() {
        // A restore gives the id back out, and whatever was left under it
        // would belong to the tab that comes back.
        let mut app = App::new();
        let tab = app.layout().focused();
        app.vim.tab_mut(tab).marks.insert('a', (1, 0));
        app.vim.tab_mut(tab).jump_list.push((2, 0));
        let owner = Owner::Buffer(crate::window::test_support::terminal_in(&mut app, tab));
        app.tabs.set_name(owner, Some("work".to_string()));
        app.tabs.set_program_title(owner, "vim".to_string());

        app.drop_tab_state(tab);

        assert!(app.vim.tab(tab).is_none());
        assert_eq!(app.tabs.name(owner), None);
        assert_eq!(app.tabs.program_title(owner), None);
    }

    #[test]
    fn test_an_empty_name_puts_the_tab_back_to_its_own_title() {
        let mut state = TabsState::default();
        let tab = Owner::Page(TabId(3));
        state.set_name(tab, Some("work".to_string()));
        state.set_name(tab, Some(String::new()));
        assert_eq!(state.name(tab), None);
    }

    #[test]
    fn test_new_mux_tab_attaches_and_replays() {
        use std::io::{Read, Write};
        #[cfg(unix)]
        use std::os::unix::net::UnixListener;
        #[cfg(windows)]
        use uds_windows::UnixListener;
        use winter_mux::protocol::{self, ServerMessage};

        fn read_frame(conn: &mut impl Read) -> Vec<u8> {
            let mut len_bytes = [0u8; 4];
            conn.read_exact(&mut len_bytes).unwrap();
            let mut framed = len_bytes.to_vec();
            let mut body = vec![0u8; u32::from_be_bytes(len_bytes) as usize];
            conn.read_exact(&mut body).unwrap();
            framed.extend(body);
            framed
        }

        let path =
            std::env::temp_dir().join(format!("winter-app-mux-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let socket_path = path.to_string_lossy().to_string();

        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _attach = read_frame(&mut conn); // pane's Attach
            for frame in [
                protocol::encode(&ServerMessage::Attached {
                    session: "work".into(),
                    cols: 80,
                    rows: 24,
                    pid: None,
                }),
                protocol::encode(&ServerMessage::Output {
                    session: "work".into(),
                    bytes: b"mux tab live\n".to_vec(),
                }),
            ] {
                conn.write_all(&frame).unwrap();
            }
            // Consume the attach-time Resize, then close.
            let _ = read_frame(&mut conn);
        });

        let mut app = App::new();
        app.new_mux_tab_at(&socket_path, "work");
        // The bootstrap tab plus the new mux tab, side by side in one pane.
        assert_eq!(app.layout().members().len(), 2);
        let focused = app.layout().focused();
        assert_eq!(
            app.open_tabs.terminal(&focused).unwrap().mux_session(),
            Some("work")
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut text = String::new();
        while Instant::now() < deadline {
            if let Some(terminal) = app.open_tabs.terminal_mut(&focused) {
                terminal.drain_output();
            }
            text = app.open_tabs.terminal(&focused).unwrap().grid().to_text();
            if text.contains("mux tab live") {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            text.contains("mux tab live"),
            "attached pane must render session output, got: {text}"
        );
        assert_eq!(app.tab_title(focused), "mux: work");

        // Detaching closes the pane's tab view; the session itself lives
        // on the server, out of the app's hands.
        app.run_command("detach_mux_session", focused);
        assert_eq!(
            app.layout().members().len(),
            1,
            "the mux tab must be closed"
        );
        assert!(!app.open_tabs.is_terminal(&focused));
        assert!(app.parts.notice_text().is_some());

        let _ = server.join();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_closing_the_shown_tab_shows_the_one_shown_before_it() {
        let mut app = app_with_tabs(3);
        app.switch_tab(2);
        app.close_tab(TabId(2));
        assert_eq!(app.layout().members(), vec![TabId(0), TabId(1)]);
        assert_eq!(app.layout().focused(), TabId(0));
    }

    #[test]
    fn test_switch_tab_shows_the_tab_at_that_strip_position() {
        let mut app = app_with_tabs(3);
        app.switch_tab(2);
        assert_eq!(app.layout().focused(), TabId(2));
        assert_eq!(
            app.layout().recent_in_pane(TabId(2)),
            vec![TabId(2), TabId(0), TabId(1)]
        );
        assert!(app.tabs.recent_walk.is_none());
    }

    #[test]
    fn test_the_recently_used_walk_steps_both_ways_without_reshuffling() {
        let mut app = app_with_tabs(3);
        app.switch_tab(2);
        app.switch_tab(1); // Recency now [1, 2, 0], showing 1.

        // Back steps toward less recently shown, holding the order still.
        app.recently_used_tab(true);
        assert_eq!(app.layout().focused(), TabId(2));
        app.recently_used_tab(true);
        assert_eq!(app.layout().focused(), TabId(0));

        // Forward steps toward more recently shown.
        app.recently_used_tab(false);
        assert_eq!(app.layout().focused(), TabId(2));
        let walk = app.tabs.recent_walk.as_ref().unwrap();
        assert_eq!(walk.order, vec![TabId(1), TabId(2), TabId(0)]);
    }

    #[test]
    fn test_the_recently_used_walk_stops_at_either_end() {
        let mut app = app_with_tabs(3);
        app.switch_tab(2);
        app.switch_tab(1); // Recency now [1, 2, 0], showing 1.
        app.recently_used_tab(false);
        assert_eq!(
            app.layout().focused(),
            TabId(1),
            "the newest stays: no wrapping"
        );
        app.recently_used_tab(true);
        app.recently_used_tab(true);
        app.recently_used_tab(true);
        assert_eq!(
            app.layout().focused(),
            TabId(0),
            "the oldest stays: no wrapping"
        );
    }

    #[test]
    fn test_deliberate_switch_ends_the_recency_walk() {
        let mut app = app_with_tabs(3);
        app.switch_tab(1);
        app.recently_used_tab(true);
        assert!(app.tabs.recent_walk.is_some());
        app.switch_tab(2);
        assert!(app.tabs.recent_walk.is_none());
        assert_eq!(app.layout().recent_in_pane(TabId(2))[0], TabId(2));
    }

    #[test]
    fn test_the_recently_used_walk_starts_over_after_focus_moves_by_other_means() {
        let mut app = app_with_tabs(3);
        app.switch_tab(2);
        app.switch_tab(1); // Recency now [1, 2, 0], showing 1.
        app.recently_used_tab(true);
        assert_eq!(app.layout().focused(), TabId(2));

        // A click or a jump back focuses a tab of the walk without `show_tab`.
        app.set_focus(TabId(1));
        app.recently_used_tab(true);
        assert_eq!(
            app.layout().focused(),
            TabId(2),
            "back steps from the tab now shown, not from where the walk stood"
        );
    }

    #[test]
    fn test_the_recently_used_walk_does_nothing_with_one_tab() {
        let mut app = App::new();
        let only = app.layout().focused();
        app.recently_used_tab(true);
        app.recently_used_tab(false);
        assert_eq!(app.layout().focused(), only);
        assert!(app.tabs.recent_walk.is_none());
    }

    #[test]
    fn test_switch_to_pane_shows_a_hidden_tab() {
        let mut app = App::new();
        let first = app.layout().focused();
        app.new_tab();
        let second = app.layout().focused();
        assert_ne!(first, second);
        assert_eq!(
            app.layout().shown_tabs(),
            vec![second],
            "one pane, showing the new tab"
        );

        app.switch_to_tab(first);
        assert_eq!(app.layout().focused(), first);
        assert_eq!(app.layout().shown_tabs(), vec![first]);
    }

    #[test]
    fn test_cycle_tab_does_not_wrap_around() {
        let mut app = app_with_tabs(3);
        // app_with_tabs creates tabs [0, 1, 2] in one pane, with focused = TabId(0).
        assert_eq!(app.layout().focused(), TabId(0));

        // Stepping backward at the first tab does not wrap around.
        app.cycle_tab(false);
        assert_eq!(app.layout().focused(), TabId(0));

        // Stepping forward advances through tabs.
        app.cycle_tab(true);
        assert_eq!(app.layout().focused(), TabId(1));
        app.cycle_tab(true);
        assert_eq!(app.layout().focused(), TabId(2));

        // Stepping forward at the last tab does not wrap around.
        app.cycle_tab(true);
        assert_eq!(app.layout().focused(), TabId(2));

        // Stepping backward works again.
        app.cycle_tab(false);
        assert_eq!(app.layout().focused(), TabId(1));
    }
}

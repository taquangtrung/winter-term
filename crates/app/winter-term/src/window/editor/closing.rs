//! Closing editor tabs, panes, and the window, and killing buffers: asking
//! first when something would be lost (unsaved edits, a running program,
//! unfinished jobs), and answering that question.
//!
//! Closing an editor's tab buries its buffer, which loses nothing and so asks
//! nothing; killing the buffer is what lets it go. Closing a terminal's tab
//! buries it too while a program runs in it (an agent, a build, a server),
//! which runs on out of sight; at its prompt the shell has nothing to lose
//! and ends. Killing the terminal ends it whatever runs.

use misty::Confirmation;
use winter_model::layout::TabId;

use crate::window::App;
use crate::window::editor::buffers::BufferId;
use crate::window::input::overlay::Asker;
use crate::window::layout::mux_terminals::is_terminal_session;

use crate::window::EditorHost;

// ========================================================================
// Constants
// ========================================================================

/// How a running program is named when the system does not say.
const RUNNING_PROGRAM: &str = "a program";

/// The most names a close question lists before saying how many more.
const LISTED: usize = 5;

// ========================================================================
// Data Structures
// ========================================================================

/// What is going: some tabs, which ends the mux sessions `mux-terminals`
/// started in them, or the whole window, which ends no mux session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Going {
    Tabs,
    Window,
}

/// Something a close would lose, naming what it is lost in: the question's
/// title is chosen by which kinds there are, and how many.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Loss {
    /// Programs, builds, or jobs that closing ends.
    Running(Vec<String>),
    /// Buffers whose edits are on no disk.
    Unsaved(Vec<String>),
}

impl Loss {
    /// The loss as a sentence of the question's message, naming what it is
    /// in.
    fn sentence(&self) -> String {
        match self {
            Loss::Running(names) => format!("Still running: {}.", listed(names)),
            Loss::Unsaved(names) => format!("Not saved: {}.", listed(names)),
        }
    }
}

/// What the host is waiting to close once its question is answered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum PendingClose {
    /// Every pane but the one holding this tab.
    OtherPanes(TabId),
    /// Every tab but this one, in its pane.
    OtherTabs(TabId),
    /// Tabs to the left of this one, in its pane.
    TabsToLeft(TabId),
    /// Tabs to the right of this one, in its pane.
    TabsToRight(TabId),
    /// The pane holding this tab, and every tab in it.
    Terminal(TabId),
    /// This one tab.
    Tab(TabId),
    /// This buffer, and every tab showing it.
    Kill(BufferId),
    /// The whole window.
    Quit,
    /// The window, replaced by the binary now on disk.
    Reload,
    /// The window reloaded for the extensions enabled or disabled, asking
    /// first, as any reload does, about what it would lose.
    ReloadForExtensions,
    /// Everything in the window, for the workspace a switch goes to (see
    /// [`crate::window::workspace::WorkspaceState::switch_to`]).
    Switch,
    /// What an agent action, or restarting the agents' mux server, asked
    /// about before going on (see the agents' own `Asked`, which keeps
    /// what for).
    Agent,
}

/// Whether an editor tab's buffer outlives the tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Closing {
    /// The buffer is buried: an editor closed with `q`, a pane merged away, a
    /// tab closed. A terminal is buried only while its program runs on in a
    /// mux session of its own, an agent's; any other ends with its tab, after
    /// asking when a program runs in it.
    Keep,
    /// The window's tabs put aside by a workspace switch: buried as `Keep`
    /// buries them, and a terminal with any program running in it too.
    Park,
    /// The buffer is killed with its tab: a commit message's companion diff,
    /// a terminal whose shell exited on its own.
    Forget,
}

// ========================================================================
// PendingClose Implementations
// ========================================================================

impl PendingClose {
    /// The tab the close is about, whose own closing makes the question moot.
    /// `None` for the whole window, which no single tab stands for.
    pub(in crate::window) fn subject(self) -> Option<TabId> {
        match self {
            Self::OtherPanes(tab)
            | Self::OtherTabs(tab)
            | Self::TabsToLeft(tab)
            | Self::TabsToRight(tab)
            | Self::Terminal(tab)
            | Self::Tab(tab) => Some(tab),
            Self::Agent
            | Self::Kill(_)
            | Self::Quit
            | Self::Reload
            | Self::ReloadForExtensions
            | Self::Switch => None,
        }
    }
}

// ========================================================================
// App: closing
// ========================================================================

impl App {
    /// Close the editor tab `tab_id`, burying its buffer.
    pub(in crate::window) fn close_editor(&mut self, tab_id: TabId) {
        self.close_tab_now(tab_id, Closing::Keep);
    }

    /// Kill the buffer tab `tab` shows; a page, which has none, only
    /// closes.
    pub(in crate::window) fn kill_shown_buffer(&mut self, tab: TabId) {
        match self.open_tabs.buffer_of(&tab) {
            Some(buffer) => self.kill_buffer(buffer),
            None => self.close_tab_now(tab, Closing::Forget),
        }
    }

    /// Kill buffer `buffer`, asking first about unsaved text or a build or
    /// search still running, or for a terminal, shown or buried, about a
    /// program running in it. A run Output lists only closes its tabs:
    /// Output keeps it.
    pub(in crate::window) fn kill_buffer(&mut self, buffer: BufferId) {
        if self.is_run(buffer) {
            // A run's buffer is Output's: its tabs close, and it stays there,
            // buried, until `x` there lets it go.
            for view in self.open_tabs.views_of_buffer(buffer) {
                self.close_tab_now(view, Closing::Keep);
            }
            return;
        }
        let what = match self.open_tabs.is_terminal_buffer(buffer) {
            true => "terminal",
            false => "buffer",
        };
        let mut lost = self.unsaved_reasons(&[buffer]);
        lost.extend(self.running_reason(&[buffer], Going::Tabs));
        lost.extend(self.busy_reason(buffer));
        if !self.ask_close(lost, what, PendingClose::Kill(buffer)) {
            self.kill_buffer_now(buffer);
        }
    }

    /// Kill buffer `buffer` without asking: every tab showing it closes,
    /// and it is let go, its editor told it is over.
    pub(in crate::window) fn kill_buffer_now(&mut self, buffer: BufferId) {
        for view in self.open_tabs.views_of_buffer(buffer) {
            if !self.reap_floating_terminal(view) && !self.close_parked_tab(view) {
                self.close_tab_now(view, Closing::Forget);
            }
        }
        // The window's last tab stays, the window quitting instead.
        let views = self.open_tabs.views_of_buffer(buffer);
        if views.iter().any(|view| self.layout().contains(*view)) {
            return;
        }
        // Buried: let go of here.
        if let Some(released) = self.open_tabs.release(buffer) {
            self.forget_released(buffer, released);
        }
    }

    /// Whether closing tab `tab` with `closing` buries its buffer rather
    /// than letting go of it: a terminal with a program running in it, as
    /// `closing` says, and an editor's last view, when the editor says it is
    /// worth keeping (see [`winter_model::editor::Editor::is_kept_when_closed`]).
    /// Closing one of several views of a buffer only closes the view.
    pub(in crate::window) fn buries(&self, tab: TabId, closing: Closing) -> bool {
        if let Some(terminal) = self.open_tabs.terminal(&tab) {
            let runs_on = terminal
                .mux_session()
                .is_some_and(|session| !is_terminal_session(session));
            return terminal.has_foreground_process()
                && match closing {
                    Closing::Keep => runs_on,
                    Closing::Park => true,
                    Closing::Forget => false,
                };
        }
        matches!(closing, Closing::Keep | Closing::Park)
            && self.open_tabs.views_of(&tab).len() == 1
            && self.open_tabs.page(&tab).is_some_and(|slot| {
                slot.page
                    .as_editor()
                    .is_some_and(|editor| editor.is_kept_when_closed())
            })
    }

    /// The buffers the tabs among `tabs` show, each once: what closing them
    /// could lose. A page loses nothing.
    fn buffers_shown(&self, tabs: &[TabId]) -> Vec<BufferId> {
        let mut buffers: Vec<BufferId> = Vec::new();
        for buffer in tabs.iter().filter_map(|tab| self.open_tabs.buffer_of(tab)) {
            if !buffers.contains(&buffer) {
                buffers.push(buffer);
            }
        }
        buffers
    }

    /// The buffers the Floating Terminals hold.
    fn floating_buffers(&self) -> Vec<BufferId> {
        self.buffers_shown(&self.parts.floating.tabs())
    }

    /// Ask before closing a pane whose editor tabs hold edits on no disk, or
    /// whose terminal has a program running in it.
    ///
    /// Returns whether the question was asked, which is the caller's cue to
    /// wait for the answer rather than close now. A shell sitting at its
    /// prompt has nothing to lose, but a program in the way (an agent, an
    /// editor, a build) is ended with the pane.
    pub(in crate::window) fn ask_before_closing_pane(&mut self, tab_id: TabId) -> bool {
        let tabs = self.let_go(self.layout().tabs_in_pane(tab_id), Closing::Keep);
        self.ask_before_closing(&tabs, "pane", PendingClose::Terminal(tab_id))
    }

    /// The same, for every pane but the one holding `keep`.
    pub(in crate::window) fn ask_before_closing_others(&mut self, keep: TabId) -> bool {
        let others = self.let_go(self.other_panes_tabs(keep), Closing::Keep);
        self.ask_before_closing(&others, "other panes", PendingClose::OtherPanes(keep))
    }

    /// The same, for every tab in `keep`'s pane but `keep`.
    pub(in crate::window) fn ask_before_closing_other_tabs(&mut self, keep: TabId) -> bool {
        let others: Vec<TabId> = self
            .layout()
            .tabs_in_pane(keep)
            .into_iter()
            .filter(|tab| *tab != keep)
            .collect();
        let others = self.let_go(others, Closing::Keep);
        self.ask_before_closing(&others, "other tabs", PendingClose::OtherTabs(keep))
    }

    /// The same, for tabs to the left of `keep` in its pane.
    pub(in crate::window) fn ask_before_closing_tabs_to_left(&mut self, keep: TabId) -> bool {
        let tabs = self.layout().tabs_in_pane(keep);
        let Some(pos) = tabs.iter().position(|&tab| tab == keep) else {
            return false;
        };
        let to_close = self.let_go(tabs[..pos].to_vec(), Closing::Keep);
        self.ask_before_closing(
            &to_close,
            "tabs to the left",
            PendingClose::TabsToLeft(keep),
        )
    }

    /// The same, for tabs to the right of `keep` in its pane.
    pub(in crate::window) fn ask_before_closing_tabs_to_right(&mut self, keep: TabId) -> bool {
        let tabs = self.layout().tabs_in_pane(keep);
        let Some(pos) = tabs.iter().position(|&tab| tab == keep) else {
            return false;
        };
        let to_close = self.let_go(tabs[pos + 1..].to_vec(), Closing::Keep);
        self.ask_before_closing(
            &to_close,
            "tabs to the right",
            PendingClose::TabsToRight(keep),
        )
    }

    /// The same, for one tab.
    pub(in crate::window) fn ask_before_closing_tab(&mut self, tab_id: TabId) -> bool {
        let tabs = self.let_go(vec![tab_id], Closing::Keep);
        self.ask_before_closing(&tabs, "tab", PendingClose::Tab(tab_id))
    }

    /// The same, for the whole window, with the workspaces put aside in it
    /// and the buried buffers.
    pub(in crate::window) fn ask_before_quitting(&mut self) -> bool {
        let lost = self.quit_losses();
        self.ask_close(lost, "window", PendingClose::Quit)
    }

    /// Whether quitting now would lose something worth asking about.
    pub(in crate::window) fn would_quit_lose_anything(&self) -> bool {
        !self.quit_losses().is_empty()
    }

    /// What quitting would lose: edits on no disk anywhere in the window,
    /// buried buffers included, and programs still running, a Floating
    /// Terminal's too.
    fn quit_losses(&self) -> Vec<Loss> {
        let mut everything = self.buffers_shown(&self.every_open_tab());
        everything.extend(self.open_tabs.buried());
        everything.extend(self.floating_buffers());
        let mut lost = self.unsaved_reasons(&everything);
        lost.extend(self.running_reason(&everything, Going::Window));
        lost
    }

    /// The same, for everything in the window, before a switch to another
    /// workspace closes it.
    pub(in crate::window) fn ask_before_switching(&mut self) -> bool {
        let everything = self.let_go(self.layout().members(), Closing::Park);
        self.ask_before_closing(&everything, "window's tabs", PendingClose::Switch)
    }

    /// Ask before replacing the window with the binary on disk, when that
    /// would lose something: edits on no disk, which a reload does not carry
    /// over, and tasks still running, which it cuts off. Where the reload
    /// cannot hand the programs in the panes over to the new binary, those
    /// are asked about too, since they end with it.
    pub(in crate::window) fn ask_before_reloading(&mut self) -> bool {
        let everything = self.buffers_shown(&self.every_open_tab());
        let mut buffers = everything.clone();
        buffers.extend(self.open_tabs.buried());
        let mut lost = self.unsaved_reasons(&buffers);
        lost.extend(self.host.jobs_reason());
        // On Unix the programs of the window's own tabs, of the terminals
        // buried, and of the Floating Terminals are handed over; those of the
        // workspaces put aside are not. Elsewhere every program ends.
        let ended = match cfg!(unix) {
            true => self.buffers_shown(&self.parked_tabs()),
            false => {
                let mut all = everything;
                all.extend(self.open_tabs.buried());
                all.extend(self.floating_buffers());
                all
            }
        };
        lost.extend(self.running_reason(&ended, Going::Window));
        self.ask_close(lost, "window for the reload", PendingClose::Reload)
    }

    /// Put the question about closing `tabs`, if there is anything to ask
    /// about.
    fn ask_before_closing(&mut self, tabs: &[TabId], what: &str, pending: PendingClose) -> bool {
        let buffers = self.buffers_shown(tabs);
        let mut lost = self.unsaved_reasons(&buffers);
        lost.extend(self.running_reason(&buffers, Going::Tabs));
        self.ask_close(lost, what, pending)
    }

    /// The tabs among `tabs` that closing as `closing` says lets go of: an
    /// editor tab whose buffer is buried, or another tab still shows, and a
    /// terminal buried with its program lose nothing, so are nothing to ask
    /// about.
    fn let_go(&self, tabs: Vec<TabId>, closing: Closing) -> Vec<TabId> {
        tabs.into_iter()
            .filter(|tab| !self.buries(*tab, closing) && self.open_tabs.views_of(tab).len() <= 1)
            .collect()
    }

    /// Ask whether to close `what`, naming what would be `lost`; nothing is
    /// asked when nothing would be. Returns whether the question was put.
    fn ask_close(&mut self, lost: Vec<Loss>, what: &str, pending: PendingClose) -> bool {
        if lost.is_empty() {
            return false;
        }
        let (title, yes) = close_words(&lost);
        let asked = Confirmation::destructive(title, close_message(&lost, what), yes);
        match loses_edits(&lost) {
            true => self.confirm_lost_edits(asked, Asker::Window(pending)),
            false => self.confirm_for_window(asked, pending),
        }
        true
    }

    /// What letting `buffers` go would lose in unwritten edits, as a reason.
    fn unsaved_reasons(&self, buffers: &[BufferId]) -> Vec<Loss> {
        let unsaved = self.unsaved_in(buffers);
        match unsaved.is_empty() {
            true => Vec::new(),
            false => vec![Loss::Unsaved(unsaved)],
        }
    }

    /// What letting `buffers` go would end of the programs running in them,
    /// as `going` says what goes.
    fn running_reason(&self, buffers: &[BufferId], going: Going) -> Option<Loss> {
        let running = self.running_in(buffers, going);
        (!running.is_empty()).then_some(Loss::Running(running))
    }

    /// What killing editor buffer `buffer` would stop of the work it has
    /// under way, a build or a search, as a reason.
    fn busy_reason(&self, buffer: BufferId) -> Option<Loss> {
        let slot = self.open_tabs.buffer_page(buffer)?;
        slot.page
            .is_busy()
            .then(|| Loss::Running(vec![slot.page.title()]))
    }

    /// The program running in each terminal among `buffers` that has one
    /// beyond its shell, named as the system names it. A program in a mux
    /// session runs on past the window, and past its tab unless
    /// `mux-terminals` started the session: it is not counted. Nor is a tmux
    /// session the gallery opened, which closing its tab only detaches from.
    fn running_in(&self, buffers: &[BufferId], going: Going) -> Vec<String> {
        buffers
            .iter()
            .filter(|buffer| self.tmux_label(**buffer).is_none())
            .filter_map(|buffer| self.open_tabs.terminal_of(*buffer))
            .filter(|terminal| match terminal.mux_session() {
                None => true,
                Some(session) => going == Going::Tabs && is_terminal_session(session),
            })
            .filter(|terminal| terminal.has_foreground_process())
            .map(|terminal| {
                terminal
                    .foreground_process_name()
                    .unwrap_or_else(|| RUNNING_PROGRAM.to_string())
            })
            .collect()
    }

    /// What every editor among `buffers` is holding that is on no disk,
    /// named as the editors name themselves.
    fn unsaved_in(&self, buffers: &[BufferId]) -> Vec<String> {
        buffers
            .iter()
            .filter_map(|buffer| self.open_tabs.buffer_page(*buffer))
            .filter(|slot| {
                slot.page
                    .as_editor()
                    .is_some_and(|editor| editor.is_dirty())
            })
            .map(|slot| slot.page.title())
            .collect()
    }

    /// Close what the question was about, or nothing when the answer was not
    /// yes.
    pub(in crate::window) fn answer_close_prompt(&mut self, pending: PendingClose, yes: bool) {
        // A switch turned down is off, not waiting for another answer.
        let switch_to = match pending {
            PendingClose::Switch => self.workspace.switch_to.take(),
            _ => None,
        };
        if !yes {
            return;
        }
        match pending {
            PendingClose::OtherPanes(keep) => self.close_other_panes_now(keep),
            PendingClose::OtherTabs(keep) => self.close_other_tabs_now(keep),
            PendingClose::TabsToLeft(keep) => self.close_tabs_to_left_now(keep),
            PendingClose::TabsToRight(keep) => self.close_tabs_to_right_now(keep),
            PendingClose::Terminal(pane) => self.close_pane_now(pane),
            PendingClose::Tab(pane) => self.close_tab_now(pane, Closing::Keep),
            PendingClose::Kill(buffer) => self.kill_buffer_now(buffer),
            PendingClose::Quit => self.runtime.exit.requested = true,
            PendingClose::Reload => {
                self.runtime.exit.reload_confirmed = true;
                self.runtime.exit.reload_pending = true;
            }
            PendingClose::ReloadForExtensions => self.runtime.exit.reload_pending = true,
            PendingClose::Switch => {
                if let Some(name) = switch_to {
                    let done = self.switch_workspace_now(&name);
                    self.report(done);
                }
            }
            PendingClose::Agent => self.answer_agent_question(),
        }
        // Closing the last tab quits. The answer just given covers that tab;
        // it covers the quit only when nothing else would go with the window:
        // edits buried out of sight, or programs in a workspace put aside,
        // still have to be asked about.
        if self.runtime.exit.requested {
            let elsewhere_lost = match pending {
                PendingClose::Quit => false,
                _ => {
                    let mut elsewhere = self.buffers_shown(&self.parked_tabs());
                    elsewhere.extend(self.open_tabs.buried());
                    let mut lost = self.unsaved_reasons(&elsewhere);
                    lost.extend(self.running_reason(&elsewhere, Going::Window));
                    !lost.is_empty()
                }
            };
            self.runtime.exit.quit_confirmed = !elsewhere_lost;
        }
    }
}

// ========================================================================
// EditorHost
// ========================================================================

impl EditorHost {
    /// The tasks running for any editor, which a reload cuts off.
    fn jobs_reason(&self) -> Option<Loss> {
        let labels = self.jobs.labels();
        (!labels.is_empty()).then_some(Loss::Running(labels))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The close question's message: what is lost, each kind a sentence, then
/// what closing `what` does to it.
fn close_message(lost: &[Loss], what: &str) -> String {
    let consequence = match (loses_edits(lost), running_count(lost)) {
        (true, 0) => "loses the edits",
        (true, _) => "loses the edits and stops what is running",
        (false, 1) => "stops it",
        (false, _) => "stops them",
    };
    let sentences: Vec<String> = lost.iter().map(Loss::sentence).collect();
    format!("{} Closing the {what} {consequence}.", sentences.join(" "))
}

/// Whether unsaved edits are among the losses.
fn loses_edits(lost: &[Loss]) -> bool {
    lost.iter().any(|loss| matches!(loss, Loss::Unsaved(_)))
}

/// How many programs, builds, and jobs the losses end.
fn running_count(lost: &[Loss]) -> usize {
    lost.iter()
        .map(|loss| match loss {
            Loss::Running(names) => names.len(),
            Loss::Unsaved(_) => 0,
        })
        .sum()
}

/// `names` as a list in a sentence, up to [`LISTED`] of them and then how
/// many more: "a, b and c", "a, b, c, d, e and 2 more".
fn listed(names: &[String]) -> String {
    let shown = &names[..names.len().min(LISTED)];
    let more = names.len() - shown.len();
    let mut items: Vec<String> = shown.to_vec();
    if more > 0 {
        items.push(format!("{more} more"));
    }
    match items.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The close question's title and what its yes button says: what a yes
/// gives up, as the losses say, one program or several.
fn close_words(lost: &[Loss]) -> (&'static str, &'static str) {
    match (loses_edits(lost), running_count(lost)) {
        (true, 0) => ("Discard Unsaved Changes?", "Discard"),
        (true, _) => ("Discard Changes and Stop Programs?", "Discard and Stop"),
        (false, 1) => ("Stop Running Program?", "Stop"),
        (false, _) => ("Stop Running Programs?", "Stop All"),
    }
}

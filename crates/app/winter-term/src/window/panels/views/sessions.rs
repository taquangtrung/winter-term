//! The Sessions sidebar view: managed agents of the project on top and open
//! terminals across workspaces below, each with live status icons and quick
//! actions. Each card names the git project it works in beside its name,
//! the cards of a section in the order of their tabs, pane by pane. Its
//! number, the digit that opens it, stands before its status.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use winter_base::project;
use winter_base::watch::FileWatch;

use misty::view::{row, text};
use misty::{Element, HostedView, IconSet, ThemeToken};

use winter_model::editor::{EditorOutcome, ShownWatch};
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyTable};
use winter_model::paint::IconKind;
use winter_model::path::{abbreviate_home, expand_home};

use super::cards;
use super::{
    ListAct, ListRow, Mark, PanelList, PanelView, RowIcon, art_name, icon_view, mark_view,
};
use crate::control::AskKind;
use crate::icons;
use crate::window::agents::{Agent, AgentAction};
use crate::window::editor::buffers::BufferId;
use crate::window::picker::AgentRequest;

// ========================================================================
// Constants
// ========================================================================

/// What a card's number says on hover.
const PICK_NOTE: &str = "Press its number to select it, 0 for the last";

/// How an agent's line of background shells counts them: `2 shells
/// running in the background`.
const SHELL: &str = "shell";
const SHELLS: &str = "shells";
const BACKGROUND: &str = "background";
const SHELLS_WHERE: &str = "running in the background";

/// How an agent's line of background subagents counts them, and what it
/// says on hover before what they were asked to do.
const SUBAGENT: &str = "agent";
const SUBAGENTS: &str = "agents";
const SUBAGENTS_NOTE: &str = "Claude's subagents at work in the background";

/// What an agent's background shells say on hover, before their commands.
const SHELLS_NOTE: &str = "Running in the background";

/// What stands between a card's name and the git project it works in.
const PROJECT_SEPARATOR: &str = "\u{00b7}";

/// What the panel's switcher calls the view.
const TITLE: &str = "Sessions";

/// What it says before sessions are known, and when none exist.
const LOOKING: &str = "Looking for sessions…";
const NONE: &str = "No sessions: start an agent with Agent: New";

/// What an agent started by hand says on hover, after its folder.
const BY_HAND_NOTE: &str = "Agent: Manage gives it a branch of its own";

/// Horizontal padding cells reserved around a flush-left subtitle path.
const SUBTITLE_PAD_CELLS: usize = 2;

/// Section headings for managed agents and open terminals.
const AGENTS_HEADING: &str = "Agents";
const TERMINALS_HEADING: &str = "Terminals";
const FLOATING_HEADING: &str = "Floating";
const BACKGROUND_HEADING: &str = "Background";

/// What a session in the Background section's tooltip says it is.
const BACKGROUND_NOTE: &str = "Runs on with no tab: open to attach it, x to end it";

/// Bundled symbol icons for sections, fallback avatars, details, states, and
/// inline card actions.
const ACTION_DISCARD_ICON: &str = "trash";
const ACTION_MERGE_ICON: &str = "git-merge";
const ACTION_REVIEW_ICON: &str = "diff";
const ACTION_STOP_ICON: &str = "debug-stop";
const AGENT_FALLBACK_ICON: &str = "hubot";
const BASE_ICON: &str = "git-merge";
const DONE_ICON: &str = "check";
const FAILED_ICON: &str = "error";
const RUNNING_ICON: &str = "circle-filled";
const STOPPED_ICON: &str = "circle-outline";
const TASK_ICON: &str = "comment";
const TERMINAL_ICON: &str = "terminal";
const SUBAGENT_ICON: &str = "hubot";
const WAITING_ICON: &str = "bell";

/// The mark of an agent waiting for you whose tab has not been seen since,
/// as its tab's dot marks it.
const UNREAD_DOT: &str = "●";

/// Symbol icons always kept loaded for card action buttons and empty state.
const CARD_SYMBOL_ICONS: &[&str] = &[
    ACTION_DISCARD_ICON,
    ACTION_MERGE_ICON,
    ACTION_REVIEW_ICON,
    ACTION_STOP_ICON,
    AGENT_FALLBACK_ICON,
    SUBAGENT_ICON,
    TERMINAL_ICON,
];

/// The clicks that open a stopped managed agent's card, which starts the
/// agent again: a double click, so a stray click starts nothing.
const DOUBLE_CLICK: u8 = 2;

/// Fallback labels when a status icon is not bundled.
const DONE: &str = "done";
const RUNNING: &str = "running";
const ASKING: &str = "asking";
const STOPPED: &str = "stopped";
const WAITING: &str = "waiting";
const WORKING: &str = "working";

/// Keys reserved per agent, the card's own first.
const KEYS_PER_AGENT: usize = 4;

/// Hover notes for managed agent detail lines.
const BASE_NOTE: &str = "The branch it started from, where Agent: Merge lands it";
const TASK_NOTE: &str = "What it is doing, as its terminal's title says";

/// The Sessions view's own keys, block `panel_sessions`, ahead of the panel
/// keys.
pub(super) const KEYS: KeyTable<AgentAction> = KeyTable {
    block: "panel_sessions",
    bindings: &[
        Binding {
            action: AgentAction::Review,
            id: "review",
            keys: &["r"],
            label: "Review the Agent's Work",
        },
        Binding {
            action: AgentAction::Merge,
            id: "merge",
            keys: &["m"],
            label: "Merge the Agent",
        },
        Binding {
            action: AgentAction::Discard,
            id: "discard",
            keys: &["x"],
            label: "Discard the Agent",
        },
        Binding {
            action: AgentAction::Stop,
            id: "stop",
            keys: &["s"],
            label: "Stop the Agent",
        },
    ],
    configurable: true,
    title: "Sessions View",
};

// ========================================================================
// Data Structures
// ========================================================================

/// The managed and hand-started agents of the project, ordinary terminals
/// open in the window, and the mux sessions no tab shows, along with any
/// pending user request.
#[derive(Debug, Default)]
pub(in crate::window) struct SessionsView {
    /// Managed agents found, in row order; `None` before the first fill.
    agents: Option<Vec<Managed>>,
    /// The mux server's sessions no tab of the window shows, in row order.
    background: Vec<BackgroundEntry>,
    /// Width of the panel in cells, used to shorten paths; 0 before first draw.
    cols: usize,
    /// Hand-started agents running in open terminals, in row order.
    detected: Vec<Detected>,
    /// Ordinary open terminals, in row order; `None` before the first fill.
    entries: Option<Vec<TerminalEntry>>,
    list: PanelList,
    /// The git project each folder a card works in is in, by the folder,
    /// as found; forgotten each time the view is shown again.
    projects: HashMap<PathBuf, Option<String>>,
    /// Pending request for the window to carry out once.
    request: Option<AgentRequest>,
    /// Whether the view is currently visible.
    shown: bool,
    /// Whether the view wants the window to refresh its data.
    stale: bool,
    /// The watch on the mux server's list of sessions while the view is
    /// shown, which says when one started or ended.
    watch: ShownWatch<FileWatch>,
    /// The watch on each folder Claude keeps an agent's subagents in, while
    /// the view is shown, which says when one starts, works, or ends.
    subagent_watches: HashMap<PathBuf, FileWatch>,
    /// When the next subagent at work counts as finished unless written to
    /// again, for the cards to be looked at again then.
    subagents_quiet_at: Option<Instant>,
}

/// A mux session no tab of the window shows, as the view lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct BackgroundEntry {
    /// What it runs, without the shell it runs through.
    pub(in crate::window) command: String,
    /// Its name on the server.
    pub(in crate::window) name: String,
}

/// Where a terminal's tab is in the main area: the pane, counted in the
/// order the pane keys count them, and its place on that pane's strip, as
/// the strip numbers it; both from 1. Ordered pane first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::window) struct TabPlace {
    pub(in crate::window) pane: usize,
    pub(in crate::window) tab: usize,
}

/// The shells an agent keeps running in the background once it stops
/// working (Claude Code's, as `npm run dev`), and what their mark says of
/// them on hover.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct Background {
    commands: Vec<String>,
    note: String,
    /// What its line in the card says: how many there are.
    summary: String,
}

/// The subagents Claude Code runs in the background for an agent: what
/// they were asked to do, how its card's line counts them, what that line
/// says on hover, the folder Claude keeps their transcripts in, watched
/// while the view is shown, and when the last counts as finished unless
/// written to again.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct Subagents {
    descriptions: Vec<String>,
    note: String,
    pub(in crate::window) project: Option<PathBuf>,
    pub(in crate::window) quiet_at: Option<SystemTime>,
    summary: String,
}

/// A managed agent, as the view shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct Managed {
    pub(in crate::window) agent: Agent,
    /// The subagents it runs in the background.
    pub(in crate::window) subagents: Subagents,
    /// What it keeps running in the background, while it does not work.
    pub(in crate::window) background: Background,
    /// Where its tab is, while it has one in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    pub(in crate::window) standing: Standing,
    /// What it is doing, as its terminal's title says, while it has one.
    pub(in crate::window) task: Option<String>,
    /// Whether it waits for you and its tab has not been seen since.
    pub(in crate::window) unread: bool,
}

/// An agent started by hand in one of the window's terminals.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct Detected {
    /// Which agent it is, as `settings.darl` names it.
    pub(in crate::window) agent: String,
    /// What it keeps running in the background, while it does not work.
    pub(in crate::window) background: Background,
    /// The subagents it runs in the background.
    pub(in crate::window) subagents: Subagents,
    /// Where it works.
    pub(in crate::window) folder: Option<String>,
    /// Where its tab is, while it is in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    pub(in crate::window) standing: Standing,
    /// Its terminal.
    pub(in crate::window) terminal: BufferId,
    /// What it is doing, as its terminal's title says.
    pub(in crate::window) task: Option<String>,
    /// Whether it waits for you and its tab has not been seen since.
    pub(in crate::window) unread: bool,
}

/// How an agent stands, as every view shows it: the tab strip, this view,
/// the Sessions gallery, the agent list, and the status bar, each asking
/// [`App::tab_standing`](crate::window::App::tab_standing) and showing it as
/// [`Standing::spinner`] and [`Standing::meaning`] say.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Standing {
    /// It is stopped until you answer what it asks.
    Asking(AskKind),
    /// Its session is live; its tab says no more.
    Running,
    /// It waits for you, with work it left running in the background:
    /// shells, subagents, or both.
    Background,
    /// Its session is gone.
    Stopped,
    /// It waits for you.
    Waiting,
    /// It works.
    Working,
}

/// An ordinary terminal open in the window, as the view shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct TerminalEntry {
    /// Whether it is a Floating Terminal, in no pane.
    pub(in crate::window) floating: bool,
    /// Where its shell is.
    pub(in crate::window) folder: Option<String>,
    /// The command it ran last, once nothing runs in it: shown under its
    /// name, with how it went.
    pub(in crate::window) last: Option<String>,
    /// Where its tab is, while it is in the main area.
    pub(in crate::window) place: Option<TabPlace>,
    /// Program currently running in the terminal, when known.
    pub(in crate::window) program: Option<String>,
    pub(in crate::window) ran: Ran,
    /// Its terminal.
    pub(in crate::window) terminal: BufferId,
    /// What it runs, the command line, else the program; at its prompt, its
    /// shell; else its tab's name.
    pub(in crate::window) task: String,
    /// The parked workspace it belongs to; `None` for the active workspace.
    pub(in crate::window) workspace: Option<String>,
}

/// How an ordinary terminal's command went.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Ran {
    /// Its last command failed, with this exit code.
    Failed(i32),
    /// Its last command finished well.
    Finished,
    /// It has run nothing the shell reported, or did not say how it went.
    Idle,
    /// A command runs in it.
    Running,
    /// A command waits for a password (canonical line mode with echo off).
    Waiting,
}

// ========================================================================
// Standing Implementations
// ========================================================================

impl Standing {
    /// The word for it: `working`.
    pub(in crate::window) fn label(self) -> &'static str {
        match self {
            Standing::Asking(_) => ASKING,
            Standing::Running => RUNNING,
            Standing::Background => BACKGROUND,
            Standing::Stopped => STOPPED,
            Standing::Waiting => WAITING,
            Standing::Working => WORKING,
        }
    }

    /// What it means, for a tooltip.
    pub(in crate::window) fn meaning(self) -> &'static str {
        match self {
            Standing::Asking(AskKind::Input) => "Asking for input",
            Standing::Asking(AskKind::Permission) => "Asking for permission",
            Standing::Asking(AskKind::Plan) => "Asking you to approve its plan",
            Standing::Asking(AskKind::Question) => "Asking you a question",
            Standing::Running => "Running",
            Standing::Background => "Waiting, work running in the background",
            Standing::Stopped => "Stopped: Enter opens it again",
            Standing::Waiting => "Waiting for you",
            Standing::Working => "Working on a request",
        }
    }

    /// The color its spinner turns in, while one turns: the busy color for
    /// an agent at work, the running orange for one waiting on work it left
    /// running in the background.
    pub(in crate::window) fn spinner(self) -> Option<ThemeToken> {
        match self {
            Standing::Working => Some(ThemeToken::Busy),
            Standing::Background => Some(ThemeToken::Running),
            Standing::Asking(_) | Standing::Running | Standing::Stopped | Standing::Waiting => None,
        }
    }

    /// The symbol, in the warning color, of an agent stopped until you
    /// answer it, one for each thing it asks; `None` for any other.
    pub(in crate::window) fn asking_symbol(self) -> Option<&'static str> {
        match self {
            Standing::Asking(AskKind::Input) => Some("edit"),
            Standing::Asking(AskKind::Permission) => Some("shield"),
            Standing::Asking(AskKind::Plan) => Some("checklist"),
            Standing::Asking(AskKind::Question) => Some("question"),
            Standing::Running
            | Standing::Background
            | Standing::Stopped
            | Standing::Waiting
            | Standing::Working => None,
        }
    }

    /// Whether it waits for you, shells running or not.
    pub(in crate::window) fn waits(self) -> bool {
        matches!(self, Standing::Background | Standing::Waiting)
    }
}

// ========================================================================
// Background Implementations
// ========================================================================

impl Background {
    /// An agent standing at `standing` keeping `commands` running: none
    /// while it works, since the command it runs then looks the same.
    pub(in crate::window) fn of(standing: Standing, commands: Vec<String>) -> Self {
        let commands = match standing {
            Standing::Working => Vec::new(),
            Standing::Asking(_)
            | Standing::Running
            | Standing::Background
            | Standing::Stopped
            | Standing::Waiting => commands,
        };
        let note = format!("{SHELLS_NOTE}: {}", commands.join(", "));
        let shells = match commands.len() {
            1 => SHELL,
            _ => SHELLS,
        };
        let summary = format!("{} {shells} {SHELLS_WHERE}", commands.len());
        Self {
            commands,
            note,
            summary,
        }
    }

    /// Whether it keeps nothing running.
    fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

// ========================================================================
// Subagents Implementations
// ========================================================================

impl Subagents {
    /// The subagents `descriptions` names, at work in the background in
    /// Claude's `project` folder until `quiet_at`.
    pub(in crate::window) fn new(
        project: Option<PathBuf>,
        descriptions: Vec<String>,
        quiet_at: Option<SystemTime>,
    ) -> Self {
        let agents = match descriptions.len() {
            1 => SUBAGENT,
            _ => SUBAGENTS,
        };
        let summary = format!("{} {agents} {SHELLS_WHERE}", descriptions.len());
        let note = format!("{SUBAGENTS_NOTE}: {}", descriptions.join("; "));
        Self {
            descriptions,
            note,
            project,
            quiet_at,
            summary,
        }
    }
}

// ========================================================================
// SessionsView Implementations
// ========================================================================

impl SessionsView {
    /// Show `agents`, the managed agents found.
    /// Watch the folder of each agent's subagents while shown, and nothing
    /// else, and note when the next one at work counts as finished.
    fn follow_subagents(&mut self) {
        let all = || {
            let managed = self.managed().iter().map(|managed| &managed.subagents);
            managed.chain(self.detected.iter().map(|detected| &detected.subagents))
        };
        let wanted: HashSet<PathBuf> = match self.shown {
            true => all()
                .filter_map(|subagents| subagents.project.clone())
                .collect(),
            false => HashSet::new(),
        };
        let quiet = all().filter_map(|subagents| subagents.quiet_at).min();
        self.subagents_quiet_at = quiet.map(|at| {
            let left = at.duration_since(SystemTime::now()).unwrap_or_default();
            Instant::now() + left
        });
        self.subagent_watches
            .retain(|project, _| wanted.contains(project));
        for project in wanted {
            if !self.subagent_watches.contains_key(&project)
                && let Some(watch) = FileWatch::tree(&project)
            {
                self.subagent_watches.insert(project, watch);
            }
        }
    }

    pub(in crate::window) fn set_agents(&mut self, mut agents: Vec<Managed>) {
        agents.sort_by_key(|managed| by_place(managed.place));
        if self.agents.as_ref() != Some(&agents) {
            self.agents = Some(agents);
            self.build_rows();
        }
        self.follow_subagents();
    }

    /// Show `detected`, the agents started by hand in open terminals.
    pub(in crate::window) fn set_detected(&mut self, mut detected: Vec<Detected>) {
        detected.sort_by_key(|detected| by_place(detected.place));
        if detected != self.detected {
            self.detected = detected;
            self.build_rows();
        }
        self.follow_subagents();
    }

    /// Show `entries`, the window's ordinary open terminals.
    pub(in crate::window) fn set_terminals(&mut self, mut entries: Vec<TerminalEntry>) {
        // A parked workspace's terminals keep their groups, after the
        // active one's; the Floating Terminals come last, in the order given.
        entries.sort_by_key(|entry| {
            let place = (!entry.floating).then(|| by_place(entry.place));
            (entry.floating, entry.workspace.is_some(), place)
        });
        if self.entries.as_ref() != Some(&entries) {
            self.entries = Some(entries);
            self.build_rows();
        }
    }

    /// Show `entries`, the mux sessions no tab of the window shows.
    pub(in crate::window) fn set_background(&mut self, entries: Vec<BackgroundEntry>) {
        if entries != self.background {
            self.background = entries;
            self.build_rows();
        }
    }

    /// The managed agents currently held, or `None` before the first fill.
    pub(in crate::window) fn managed_agents(&self) -> Option<Vec<Agent>> {
        let agents = self.agents.as_ref()?;
        Some(agents.iter().map(|managed| managed.agent.clone()).collect())
    }

    /// Whether the view is currently shown.
    pub(in crate::window) fn is_shown(&self) -> bool {
        self.shown
    }

    /// Whether the window should refresh sessions, taken once when shown.
    pub(in crate::window) fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale) && self.shown
    }

    /// Ask the window to refresh on the next check while shown.
    pub(in crate::window) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// Pending action requested by the user, taken once.
    pub(in crate::window) fn take_request(&mut self) -> Option<AgentRequest> {
        self.request.take()
    }

    // --------------------------------------------------------------------
    // Row construction and lookup
    // --------------------------------------------------------------------

    /// Rebuild backing rows for keyboard navigation, icon loading, and spinner
    /// tracking.
    fn build_rows(&mut self) {
        let width = self.path_width();
        let mut projects = std::mem::take(&mut self.projects);
        let mut project = |folder: &Path| project_of(&mut projects, folder);
        let mut rows = Vec::new();
        let managed = self.managed();
        let agent_count = managed.len() + self.detected.len();
        if agent_count > 0 {
            rows.push(section_row(0, AGENTS_HEADING, agent_count));
        }
        for (at, entry) in managed.iter().enumerate() {
            let key = at * KEYS_PER_AGENT;
            let project = project(&entry.agent.worktree);
            rows.push(managed_row(key, entry, width, project));
        }
        let first_detected = self.first_detected_key();
        for (at, detected) in self.detected.iter().enumerate() {
            let key = first_detected + at * KEYS_PER_AGENT;
            let project = detected
                .folder
                .as_deref()
                .and_then(|folder| project(&expand_home(folder)));
            rows.push(detected_row(key, detected, width, project));
        }
        let first_terminal = self.first_terminal_key();
        let entries = self.entries();
        let mut at = 0;
        while at < entries.len() {
            let end = group_end(entries, at);
            let count = end - at;
            rows.push(section_row(
                first_terminal + at,
                group_heading(&entries[at]),
                count,
            ));
            for (offset, entry) in entries[at..end].iter().enumerate() {
                let project = entry
                    .folder
                    .as_deref()
                    .and_then(|folder| project(&expand_home(folder)));
                rows.push(terminal_row(
                    first_terminal + at + offset,
                    entry,
                    width,
                    project,
                ));
            }
            at = end;
        }
        let first_background = self.first_background_key();
        if !self.background.is_empty() {
            rows.push(section_row(
                first_background,
                BACKGROUND_HEADING,
                self.background.len(),
            ));
        }
        for (at, entry) in self.background.iter().enumerate() {
            rows.push(background_row(first_background + at, entry));
        }
        self.projects = projects;
        self.list.set_rows(rows);
        self.list.ensure_symbol_icons(CARD_SYMBOL_ICONS);
    }

    /// Cells available for a flush-left subtitle path.
    fn path_width(&self) -> usize {
        self.cols.saturating_sub(SUBTITLE_PAD_CELLS)
    }

    /// Managed agents loaded so far.
    fn managed(&self) -> &[Managed] {
        self.agents.as_deref().unwrap_or_default()
    }

    /// Terminal entries loaded so far.
    fn entries(&self) -> &[TerminalEntry] {
        self.entries.as_deref().unwrap_or_default()
    }

    /// First key reserved for hand-started agent rows.
    fn first_detected_key(&self) -> usize {
        self.managed().len() * KEYS_PER_AGENT
    }

    /// First key reserved for ordinary terminal rows.
    fn first_terminal_key(&self) -> usize {
        (self.managed().len() + self.detected.len()) * KEYS_PER_AGENT
    }

    /// Managed agent corresponding to `key` (either its row or a detail row).
    fn managed_at(&self, key: usize) -> Option<&Managed> {
        if key >= self.first_detected_key() {
            return None;
        }
        self.managed().get(key / KEYS_PER_AGENT)
    }

    /// Hand-started agent corresponding to `key` (either its row or a detail
    /// row).
    fn detected_at(&self, key: usize) -> Option<&Detected> {
        if key >= self.first_terminal_key() {
            return None;
        }
        let offset = key.checked_sub(self.first_detected_key())?;
        self.detected.get(offset / KEYS_PER_AGENT)
    }

    /// Terminal entry corresponding to `key`.
    fn terminal_at(&self, key: usize) -> Option<&TerminalEntry> {
        let at = key.checked_sub(self.first_terminal_key())?;
        self.entries().get(at)
    }

    /// First key reserved for the Background section's rows.
    fn first_background_key(&self) -> usize {
        self.first_terminal_key() + self.entries().len()
    }

    /// Background session corresponding to `key`.
    fn background_at(&self, key: usize) -> Option<&BackgroundEntry> {
        let at = key.checked_sub(self.first_background_key())?;
        self.background.get(at)
    }

    /// Select the background session at `key` and attach it.
    fn click_background(&mut self, key: usize, session: String) {
        self.list.select_key(key, false);
        self.request = Some(AgentRequest::AttachSession(session));
    }

    /// Selected non-heading row key.
    fn selected_key(&self) -> Option<usize> {
        self.list
            .selected_row()
            .filter(|row| !row.heading)
            .map(|row| row.key)
    }

    /// Managed agent currently under the cursor, if any.
    fn selected_managed(&self) -> Option<&Agent> {
        self.managed_at(self.selected_key()?)
            .map(|managed| &managed.agent)
    }

    // --------------------------------------------------------------------
    // Interaction handlers
    // --------------------------------------------------------------------

    /// Select the agent card at `key` and show its tab, a stopped managed
    /// agent's only on a double click, since that starts it again.
    fn click_agent(&mut self, key: usize, clicks: u8) {
        self.list.select_key(key, false);
        let stopped = self
            .managed_at(key)
            .is_some_and(|managed| !managed.agent.running);
        if !stopped || clicks >= DOUBLE_CLICK {
            self.request = self.open_request();
        }
    }

    /// Select the terminal card at `key` and show its terminal.
    fn click_terminal(&mut self, key: usize, terminal: BufferId) {
        self.list.select_key(key, false);
        self.request = Some(AgentRequest::ShowTerminal(terminal));
    }

    /// Dispatch an inline card action for a managed agent.
    fn run_card_action(&mut self, key: usize, action: AgentAction, agent: Agent) {
        self.list.select_key(key, false);
        self.request = Some(AgentRequest::Act(action, agent));
    }

    /// Request to open whatever row is currently selected.
    /// The number of the card under `key`: its place among the cards, from
    /// 1, as its digit key picks it.
    fn number_of(&self, key: usize) -> Option<usize> {
        let cards = self.list.rows.iter().filter(|row| !row.heading);
        cards
            .map(|row| row.key)
            .position(|at| at == key)
            .map(|at| at + 1)
    }

    /// Pick the card numbered `number`, the last for 0: select it, the
    /// keyboard staying here, as a click does. Nothing for a number no card
    /// has.
    fn pick(&mut self, number: u32) {
        let keys: Vec<usize> = self
            .list
            .rows
            .iter()
            .filter(|row| !row.heading)
            .map(|row| row.key)
            .collect();
        let chosen = match number {
            0 => keys.last(),
            number => keys.get(number as usize - 1),
        };
        if let Some(&key) = chosen {
            self.list.select_key(key, false);
        }
    }

    fn open_request(&self) -> Option<AgentRequest> {
        let key = self.selected_key()?;
        if let Some(managed) = self.managed_at(key) {
            return Some(AgentRequest::Open(managed.agent.clone()));
        }
        if let Some(detected) = self.detected_at(key) {
            return Some(AgentRequest::ShowTerminal(detected.terminal));
        }
        if let Some(entry) = self.terminal_at(key) {
            return Some(AgentRequest::ShowTerminal(entry.terminal));
        }
        self.background_at(key)
            .map(|entry| AgentRequest::AttachSession(entry.name.clone()))
    }
}

impl PanelView for SessionsView {
    fn title(&self) -> String {
        TITLE.to_string()
    }

    fn list(&self) -> &PanelList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut PanelList {
        &mut self.list
    }

    fn act(&mut self, act: ListAct) -> EditorOutcome {
        match act {
            ListAct::Open => self.request = self.open_request(),
            ListAct::Refresh => self.stale = true,
            // A card shows all it has, so nothing folds.
            ListAct::Collapse
            | ListAct::Expand
            | ListAct::Down
            | ListAct::First
            | ListAct::Last
            | ListAct::OpenTool
            | ListAct::Toggle
            | ListAct::Up => {}
        }
        EditorOutcome::Consumed
    }

    fn own_key(&mut self, key: &Key) -> Option<EditorOutcome> {
        // A digit picks the card it numbers, 0 the last.
        if let Some(number) = key.typed_char().and_then(|ch| ch.to_digit(10)) {
            self.pick(number);
            return Some(EditorOutcome::Consumed);
        }
        let action = table::find(&KEYS, key)?;
        // On a background session, the key that throws an agent away ends
        // it, after asking; the agents' other keys do nothing there.
        let background = self
            .selected_key()
            .and_then(|key| self.background_at(key))
            .filter(|_| action == AgentAction::Discard)
            .map(|entry| AgentRequest::AskEndSession(entry.name.clone()));
        self.request = background.or_else(|| {
            self.selected_managed()
                .cloned()
                .map(|agent| AgentRequest::Act(action, agent))
        });
        Some(EditorOutcome::Consumed)
    }

    fn fit(&mut self, _rows: usize, cols: usize) {
        if cols != self.cols {
            self.cols = cols;
            self.build_rows();
        }
    }

    fn next_tick(&self) -> Option<Instant> {
        let now = Instant::now();
        let watch = self.watch.get().and_then(|watch| watch.next_look(now));
        let subagents = self
            .subagent_watches
            .values()
            .filter_map(|watch| watch.next_look(now))
            .min();
        let quiet = self.subagents_quiet_at.filter(|_| self.shown);
        [
            self.list.next_spinner_tick(self.shown),
            watch,
            subagents,
            quiet,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self) -> EditorOutcome {
        // A session started or ended somewhere: the window lists them again.
        if self
            .watch
            .get_mut()
            .is_some_and(|watch| watch.changed(Instant::now()))
        {
            self.stale = true;
        }
        // A subagent started, worked, or ended, or one went quiet: the
        // window looks at the agents again.
        let now = Instant::now();
        let mut written = false;
        for watch in self.subagent_watches.values_mut() {
            written |= watch.changed(now);
        }
        let quiet = self.subagents_quiet_at.is_some_and(|at| at <= now);
        if written || quiet {
            self.subagents_quiet_at = None;
            self.stale = true;
        }
        EditorOutcome::Consumed
    }

    /// Shown, it watches the mux server's list of sessions, and catches up
    /// on every show, missed or not: agents change by more than the file.
    fn on_shown(&mut self) -> EditorOutcome {
        self.shown = true;
        self.stale = true;
        self.projects.clear();
        let _ = self.watch.show(|| {
            crate::config::state_file(winter_mux::persist::DEFS_FILE_NAME)
                .and_then(|path| FileWatch::start(&path))
        });
        self.follow_subagents();
        EditorOutcome::Consumed
    }

    /// Out of sight it watches nothing.
    fn on_hidden(&mut self) {
        self.shown = false;
        self.watch.hide();
        self.follow_subagents();
    }
}

impl HostedView for SessionsView {
    fn view(&self) -> Element<'_, Self> {
        let icons = self.list.icons();
        let managed = self.managed();
        let entries = self.entries();
        let agent_count = managed.len() + self.detected.len();
        if agent_count == 0 && entries.is_empty() && self.background.is_empty() {
            let empty = match (self.agents.as_ref(), self.entries.as_ref()) {
                (None, None) => LOOKING,
                _ => NONE,
            };
            return cards::empty_state(icons, TERMINAL_ICON, empty);
        }
        let spinner_epoch = self.list.spinner_epoch();
        let number = |key| self.number_of(key);
        let first_detected = self.first_detected_key();
        let first_terminal = self.first_terminal_key();
        let selected_key = self.selected_key();
        let selected_agent = selected_key
            .filter(|key| *key < first_terminal)
            .map(|key| key - key % KEYS_PER_AGENT);
        let mut items: Vec<Element<'_, Self>> = Vec::new();
        if agent_count > 0 {
            items.push(cards::section_bar(AGENTS_HEADING, false));
            let mut agent_cards: Vec<Element<'_, Self>> = Vec::with_capacity(agent_count);
            for (at, entry) in managed.iter().enumerate() {
                let key = at * KEYS_PER_AGENT;
                let Some(row) = self.list.row_for(key) else {
                    continue;
                };
                agent_cards.push(managed_card(
                    icons,
                    spinner_epoch,
                    key,
                    entry,
                    row,
                    number(key),
                    selected_agent == Some(key),
                ));
            }
            for (at, entry) in self.detected.iter().enumerate() {
                let key = first_detected + at * KEYS_PER_AGENT;
                let Some(row) = self.list.row_for(key) else {
                    continue;
                };
                agent_cards.push(detected_card(
                    icons,
                    spinner_epoch,
                    key,
                    entry,
                    row,
                    number(key),
                    selected_agent == Some(key),
                ));
            }
            items.push(cards::card_group(agent_cards));
        }
        let mut at = 0;
        while at < entries.len() {
            let end = group_end(entries, at);
            let count = end - at;
            let separated = at > 0 || agent_count > 0;
            items.push(cards::section_bar(group_heading(&entries[at]), separated));
            let mut terminal_cards: Vec<Element<'_, Self>> = Vec::with_capacity(count);
            for (offset, entry) in entries[at..end].iter().enumerate() {
                let key = first_terminal + at + offset;
                let Some(row) = self.list.row_for(key) else {
                    continue;
                };
                terminal_cards.push(terminal_card(
                    icons,
                    spinner_epoch,
                    key,
                    entry,
                    row,
                    number(key),
                    selected_key == Some(key),
                ));
            }
            items.push(cards::card_group(terminal_cards));
            at = end;
        }
        if !self.background.is_empty() {
            let separated = agent_count > 0 || !entries.is_empty();
            items.push(cards::section_bar(BACKGROUND_HEADING, separated));
            let first_background = self.first_background_key();
            let background_cards = self
                .background
                .iter()
                .enumerate()
                .filter_map(|(at, entry)| {
                    let key = first_background + at;
                    let row = self.list.row_for(key)?;
                    Some(background_card(
                        icons,
                        key,
                        entry,
                        row,
                        number(key),
                        selected_key == Some(key),
                    ))
                })
                .collect();
            items.push(cards::card_group(background_cards));
        }
        cards::card_list(items)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Card view for a managed agent: brand icon, branch, status icon, flush-left
/// worktree path, expandable details, and quick inline action buttons.
fn managed_card<'a>(
    icons: &'a IconSet,
    spinner_epoch: Option<Instant>,
    key: usize,
    managed: &'a Managed,
    list_row: &'a ListRow,
    number: Option<usize>,
    selected: bool,
) -> Element<'a, SessionsView> {
    let agent = &managed.agent;
    let mut header: Vec<Element<'a, SessionsView>> = Vec::from_iter(number_view(key, number));
    if let Some(icon) = list_row.icon.as_ref()
        && let Some(drawn) = cards::leading_icon(icons, icon)
    {
        header.push(drawn);
    }
    let id = |part: &str| format!("session-agent/{}/{part}", agent.branch);
    header.extend(name_parts(&agent.branch, list_row.detail.as_deref(), id));
    if let Some(mark) = list_row.mark.as_ref() {
        header.push(mark_view(icons, spinner_epoch, mark));
    }

    let mut lines: Vec<Element<'a, SessionsView>> = vec![row(header).gap(cards::inline_gap())];
    let id = |part: &str| format!("session-card/{key}/{part}");
    lines.extend(folder_line(list_row.subtitle.as_deref(), id));
    lines.extend(background_view(icons, &managed.background));
    lines.extend(subagents_view(icons, &managed.subagents));
    if let Some(task) = managed.task.as_deref() {
        lines.push(cards::detail_line(
            icons, TASK_ICON, "Task", task, TASK_NOTE,
        ));
    }
    if let Some(base) = agent.base.as_deref() {
        lines.push(cards::detail_line(
            icons,
            BASE_ICON,
            "Base branch",
            base,
            BASE_NOTE,
        ));
    }
    let mut actions: Vec<Element<'a, SessionsView>> = Vec::new();
    let review_agent = agent.clone();
    if let Some(btn) = cards::action_button(
        icons,
        ACTION_REVIEW_ICON,
        "Review (r)",
        ThemeToken::Muted,
        move |view: &mut SessionsView, _| {
            view.run_card_action(key, AgentAction::Review, review_agent.clone())
        },
    ) {
        actions.push(btn);
    }
    let merge_agent = agent.clone();
    if let Some(btn) = cards::action_button(
        icons,
        ACTION_MERGE_ICON,
        "Merge (m)",
        ThemeToken::Muted,
        move |view: &mut SessionsView, _| {
            view.run_card_action(key, AgentAction::Merge, merge_agent.clone())
        },
    ) {
        actions.push(btn);
    }
    if managed.standing != Standing::Stopped {
        let stop_agent = agent.clone();
        if let Some(btn) = cards::action_button(
            icons,
            ACTION_STOP_ICON,
            "Stop (s)",
            ThemeToken::Muted,
            move |view: &mut SessionsView, _| {
                view.run_card_action(key, AgentAction::Stop, stop_agent.clone())
            },
        ) {
            actions.push(btn);
        }
    }
    let discard_agent = agent.clone();
    if let Some(btn) = cards::action_button(
        icons,
        ACTION_DISCARD_ICON,
        "Discard (x)",
        ThemeToken::Danger,
        move |view: &mut SessionsView, _| {
            view.run_card_action(key, AgentAction::Discard, discard_agent.clone())
        },
    ) {
        actions.push(btn);
    }
    if !actions.is_empty() {
        lines.push(row(actions).gap(cards::inline_gap()));
    }
    cards::card_shell(
        format!("session-agent/{}", agent.branch),
        selected,
        list_row.tooltip.as_deref(),
        lines,
        move |view: &mut SessionsView, press| view.click_agent(key, press.clicks),
    )
}

/// Card view for a hand-started terminal agent.
fn detected_card<'a>(
    icons: &'a IconSet,
    spinner_epoch: Option<Instant>,
    key: usize,
    detected: &'a Detected,
    list_row: &'a ListRow,
    number: Option<usize>,
    selected: bool,
) -> Element<'a, SessionsView> {
    let mut header: Vec<Element<'a, SessionsView>> = Vec::from_iter(number_view(key, number));
    if let Some(icon) = list_row.icon.as_ref()
        && let Some(drawn) = cards::leading_icon(icons, icon)
    {
        header.push(drawn);
    }
    let id = |part: &str| format!("session-detected/{}/{part}", detected.terminal.0);
    header.extend(name_parts(&detected.agent, list_row.detail.as_deref(), id));
    if let Some(mark) = list_row.mark.as_ref() {
        header.push(mark_view(icons, spinner_epoch, mark));
    }

    let mut lines: Vec<Element<'a, SessionsView>> = vec![row(header).gap(cards::inline_gap())];
    let id = |part: &str| format!("session-card/{key}/{part}");
    lines.extend(folder_line(list_row.subtitle.as_deref(), id));
    lines.extend(background_view(icons, &detected.background));
    lines.extend(subagents_view(icons, &detected.subagents));
    if let Some(task) = detected.task.as_deref() {
        lines.push(cards::detail_line(
            icons, TASK_ICON, "Task", task, TASK_NOTE,
        ));
    }
    cards::card_shell(
        format!("session-detected/{}", detected.terminal.0),
        selected,
        list_row.tooltip.as_deref(),
        lines,
        move |view: &mut SessionsView, press| view.click_agent(key, press.clicks),
    )
}

/// Card view for an open terminal: app or terminal icon, command/task label,
/// optional status icon, and flush-left cwd path.
fn terminal_card<'a>(
    icons: &'a IconSet,
    spinner_epoch: Option<Instant>,
    key: usize,
    entry: &'a TerminalEntry,
    list_row: &'a ListRow,
    number: Option<usize>,
    selected: bool,
) -> Element<'a, SessionsView> {
    // Its parts come and go (a folder, a last command, a mark moving under
    // the name), so each keeps its own id.
    let terminal = entry.terminal;
    let id = |part: &str| format!("session-term/{}/{part}", terminal.0);
    let mut header: Vec<Element<'a, SessionsView>> = Vec::from_iter(number_view(key, number));
    if let Some(icon) = list_row.icon.as_ref()
        && let Some(drawn) = cards::leading_icon(icons, icon)
    {
        header.push(drawn.id(id("icon")));
    }
    header.extend(name_parts(&entry.task, list_row.detail.as_deref(), id));
    // How the last command went sits beside it, under the name; a command
    // running says so beside the name.
    let mark = list_row
        .mark
        .as_ref()
        .map(|mark| mark_view(icons, spinner_epoch, mark).id(id("mark")));
    let mut last = entry
        .last
        .as_deref()
        .map(|command| vec![Element::from(text(command)).grow(1.0).id(id("command"))]);
    match (&mut last, mark) {
        (Some(last), Some(mark)) => last.push(mark),
        (None, Some(mark)) => header.push(mark),
        (_, None) => {}
    }

    let mut lines: Vec<Element<'a, SessionsView>> =
        vec![row(header).gap(cards::inline_gap()).id(id("name"))];
    lines.extend(folder_line(list_row.subtitle.as_deref(), id));
    if let Some(last) = last {
        lines.push(row(last).gap(cards::inline_gap()).id(id("last")));
    }
    cards::card_shell(
        format!("session-term/{}", terminal.0),
        selected,
        list_row.tooltip.as_deref(),
        lines,
        move |view: &mut SessionsView, _| view.click_terminal(key, terminal),
    )
}

/// Card view for a mux session no tab shows: its name, and what it runs
/// under it; a press attaches it.
fn background_card<'a>(
    icons: &'a IconSet,
    key: usize,
    entry: &'a BackgroundEntry,
    list_row: &'a ListRow,
    number: Option<usize>,
    selected: bool,
) -> Element<'a, SessionsView> {
    let mut header: Vec<Element<'a, SessionsView>> = Vec::from_iter(number_view(key, number));
    if let Some(icon) = list_row.icon.as_ref()
        && let Some(drawn) = cards::leading_icon(icons, icon)
    {
        header.push(drawn);
    }
    header.push(Element::from(text(entry.name.as_str())).grow(1.0));
    let lines = vec![
        row(header).gap(cards::inline_gap()),
        Element::from(text(entry.command.as_str())),
    ];
    let session = entry.name.clone();
    cards::card_shell(
        format!("session-background/{}", entry.name),
        selected,
        list_row.tooltip.as_deref(),
        lines,
        move |view: &mut SessionsView, _| view.click_background(key, session.clone()),
    )
}

/// The row for a mux session no tab shows.
fn background_row(key: usize, entry: &BackgroundEntry) -> ListRow {
    ListRow {
        icon: Some(RowIcon::new(
            IconKind::Symbol {
                name: TERMINAL_ICON,
            },
            "Background session",
            ThemeToken::Muted,
        )),
        key,
        label: entry.name.clone(),
        subtitle: Some(entry.command.clone()),
        tooltip: Some(BACKGROUND_NOTE.to_string()),
        ..ListRow::default()
    }
}

/// Where the group of terminals starting at `at` in `entries` ends: the
/// window's workspace's, a workspace put aside's, or the Floating
/// Terminals.
fn group_end(entries: &[TerminalEntry], at: usize) -> usize {
    let group = |entry: &TerminalEntry| (entry.floating, entry.workspace.clone());
    let first = group(&entries[at]);
    entries[at..]
        .iter()
        .position(|entry| group(entry) != first)
        .map_or(entries.len(), |offset| at + offset)
}

/// The heading over the group of terminals `entry` opens.
fn group_heading(entry: &TerminalEntry) -> &str {
    match (entry.floating, entry.workspace.as_deref()) {
        (true, _) => FLOATING_HEADING,
        (false, Some(name)) => name,
        (false, None) => TERMINALS_HEADING,
    }
}

/// A section header row with a title and item count badge.
fn section_row(key: usize, label: &str, count: usize) -> ListRow {
    ListRow {
        detail: Some(count.to_string()),
        heading: true,
        key,
        label: label.to_string(),
        ..ListRow::default()
    }
}

/// Leading icon for an agent: its bundled app icon when available, otherwise a
/// robot symbol muted when stopped.
fn agent_icon(name: &str, standing: Standing) -> RowIcon {
    let color = match (icons::has_program_icon(name), standing) {
        (false, Standing::Stopped) => ThemeToken::Muted,
        _ => ThemeToken::Foreground,
    };
    RowIcon::new(agent_icon_kind(name), name, color)
}

/// The icon of the agent `name`: its bundled app icon when there is one,
/// otherwise a robot symbol.
pub(in crate::window) fn agent_icon_kind(name: &str) -> IconKind {
    match icons::has_program_icon(name) {
        true => IconKind::Program {
            name: name.to_string(),
        },
        false => IconKind::Symbol {
            name: AGENT_FALLBACK_ICON,
        },
    }
}

/// Leading icon for a terminal: its program's bundled app icon when available,
/// otherwise a terminal symbol lit while active.
fn terminal_icon(program: Option<&str>, ran: Ran) -> RowIcon {
    if let Some(name) = program.filter(|name| icons::has_program_icon(name)) {
        return RowIcon::new(
            IconKind::Program {
                name: name.to_string(),
            },
            name,
            ThemeToken::Foreground,
        );
    }
    let color = match ran {
        Ran::Running | Ran::Waiting => ThemeToken::Foreground,
        Ran::Failed(_) | Ran::Finished | Ran::Idle => ThemeToken::Muted,
    };
    RowIcon::new(
        IconKind::Symbol {
            name: TERMINAL_ICON,
        },
        "Terminal",
        color,
    )
}

/// Backing row for a managed agent under `key`.
fn managed_row(key: usize, managed: &Managed, width: usize, project: Option<String>) -> ListRow {
    let agent = &managed.agent;
    let folder = abbreviate_home(&agent.worktree);
    let started = agent
        .base
        .as_ref()
        .map(|base| format!("Started from {base}"));
    let tooltip = card_tooltip(
        &agent.branch,
        project.as_deref(),
        Some(&folder),
        managed.place,
        started,
    );
    ListRow {
        detail: project,
        icon: Some(agent_icon(&agent.kind, managed.standing)),
        key,
        label: agent.branch.clone(),
        mark: agent_mark(managed.standing, managed.unread),
        subtitle: Some(fit_path(&folder, width)),
        tooltip: Some(tooltip),
        ..ListRow::default()
    }
}

/// Backing row for a hand-started agent under `key`.
fn detected_row(key: usize, detected: &Detected, width: usize, project: Option<String>) -> ListRow {
    ListRow {
        icon: Some(agent_icon(&detected.agent, detected.standing)),
        key,
        label: detected.agent.clone(),
        mark: agent_mark(detected.standing, detected.unread),
        subtitle: detected
            .folder
            .as_deref()
            .map(|folder| fit_path(folder, width)),
        tooltip: Some(card_tooltip(
            &detected.agent,
            project.as_deref(),
            detected.folder.as_deref(),
            detected.place,
            Some(format!("Started by hand: {BY_HAND_NOTE}")),
        )),
        detail: project,
        ..ListRow::default()
    }
}

/// Backing row for a terminal entry under `key`.
fn terminal_row(
    key: usize,
    entry: &TerminalEntry,
    width: usize,
    project: Option<String>,
) -> ListRow {
    ListRow {
        tooltip: Some(card_tooltip(
            &entry.task,
            project.as_deref(),
            entry.folder.as_deref(),
            entry.place,
            None,
        )),
        detail: project,
        icon: Some(terminal_icon(entry.program.as_deref(), entry.ran)),
        key,
        label: entry.task.clone(),
        mark: terminal_mark(entry.ran),
        subtitle: entry
            .folder
            .as_deref()
            .map(|folder| fit_path(folder, width)),
        ..ListRow::default()
    }
}

/// What pointing at a card says, a line each: its name and project, the
/// folder it works in in full, where its tab is (`Pane 1, tab 2`), and
/// `more` of its own.
fn card_tooltip(
    name: &str,
    project: Option<&str>,
    folder: Option<&str>,
    place: Option<TabPlace>,
    more: Option<String>,
) -> String {
    let title = match project {
        Some(project) => format!("{name} {PROJECT_SEPARATOR} {project}"),
        None => name.to_string(),
    };
    let place = place.map(|place| format!("Pane {}, tab {}", place.pane, place.tab));
    let lines = [Some(title), folder.map(str::to_string), place, more];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// A card's name line before its mark: `name`, stressed, then the git
/// `project` it works in after a dimmed dot, the last of them taking the
/// room left. Each part keeps its own id, made by `id`, as parts come and go.
fn name_parts<'a>(
    name: &'a str,
    project: Option<&'a str>,
    id: impl Fn(&str) -> String,
) -> Vec<Element<'a, SessionsView>> {
    let name = Element::from(text(name).emphasized()).id(id("title"));
    match project {
        Some(project) => vec![
            name,
            Element::from(text(PROJECT_SEPARATOR).muted()).id(id("separator")),
            Element::from(text(project)).id(id("project")).grow(1.0),
        ],
        None => vec![name.grow(1.0)],
    }
}

/// A card's folder line: where it works; `None` for none.
fn folder_line<'a>(
    folder: Option<&'a str>,
    id: impl Fn(&str) -> String,
) -> Option<Element<'a, SessionsView>> {
    Some(Element::from(text(folder?)).id(id("folder")))
}

/// A card's number, first on its first line as `1:`: the digit key that
/// picks it, `0` the last card.
fn number_view<'a>(key: usize, number: Option<usize>) -> Option<Element<'a, SessionsView>> {
    let number = number?;
    Some(
        Element::from(text(format!("{number}:")))
            .tooltip(PICK_NOTE)
            .id(format!("session-number/{key}")),
    )
}

/// The line of a card saying how many shells its agent keeps running in
/// the background, a terminal before it, saying what they run on
/// hover; `None` for none.
fn background_view<'a>(
    icons: &'a IconSet,
    background: &'a Background,
) -> Option<Element<'a, SessionsView>> {
    if background.is_empty() {
        return None;
    }
    let mut parts: Vec<Element<'a, SessionsView>> = Vec::new();
    if let Some(art) = art_name(
        icons,
        &IconKind::Symbol {
            name: TERMINAL_ICON,
        },
    ) {
        parts.push(icon_view(
            icons,
            art,
            ThemeToken::Foreground,
            &background.note,
        ));
    }
    parts.push(Element::from(text(background.summary.as_str())).grow(1.0));
    Some(
        row(parts)
            .gap(cards::inline_gap())
            .tooltip(background.note.as_str()),
    )
}

/// The line of a card saying how many subagents its agent runs in the
/// background, saying what each was asked to do on hover; `None`
/// for none.
fn subagents_view<'a>(
    icons: &'a IconSet,
    subagents: &'a Subagents,
) -> Option<Element<'a, SessionsView>> {
    if subagents.descriptions.is_empty() {
        return None;
    }
    let mut parts: Vec<Element<'a, SessionsView>> = Vec::new();
    if let Some(art) = art_name(
        icons,
        &IconKind::Symbol {
            name: SUBAGENT_ICON,
        },
    ) {
        parts.push(icon_view(
            icons,
            art,
            ThemeToken::Foreground,
            &subagents.note,
        ));
    }
    parts.push(Element::from(text(subagents.summary.as_str())).grow(1.0));
    Some(
        row(parts)
            .gap(cards::inline_gap())
            .tooltip(subagents.note.as_str()),
    )
}

/// How a card with `place` sorts: by where its tab is, one with none after.
pub(in crate::window) fn by_place(place: Option<TabPlace>) -> (bool, Option<TabPlace>) {
    (place.is_none(), place)
}

/// The git project `folder` is in, from `found` where it was looked for
/// before.
fn project_of(found: &mut HashMap<PathBuf, Option<String>>, folder: &Path) -> Option<String> {
    found
        .entry(folder.to_path_buf())
        .or_insert_with(|| project::repository_name(folder))
        .clone()
}

/// Shorten `folder` from the left to fit within `width` cells while keeping
/// the last component intact.
fn fit_path(folder: &str, width: usize) -> String {
    let mut parts: Vec<String> = folder.split('/').map(str::to_string).collect();
    let length = |parts: &[String]| {
        parts.iter().map(|part| part.chars().count()).sum::<usize>() + parts.len() - 1
    };
    let last = parts.len().saturating_sub(1);
    for at in 0..last {
        if length(&parts) <= width {
            break;
        }
        if parts[at] == "~" {
            continue;
        }
        let keep = match parts[at].starts_with('.') {
            true => 2,
            false => 1,
        };
        parts[at] = parts[at].chars().take(keep).collect();
    }
    parts.join("/")
}

/// Status mark for an agent: a waiting one's is the dot its tab wears
/// until its tab is seen, and nothing after; `None` then. One waiting on
/// shells it left running shows their spinner, seen or not, the dot coming
/// once they end.
fn agent_mark(standing: Standing, unread: bool) -> Option<Mark> {
    if standing == Standing::Waiting && unread {
        return Some(Mark {
            color: ThemeToken::Accent,
            icon: None,
            meaning: format!("{}, not seen yet", standing.meaning()),
            text: UNREAD_DOT.to_string(),
        });
    }
    // A spinner in the color its tab's turns in, so a card at work, or
    // waiting on its shells, reads as its tab does.
    let asking = standing.asking_symbol();
    let (icon, color) = match (standing.spinner(), standing) {
        // Stopped on what it asks, it shows what, in the warning color,
        // seen or not, as its tab does.
        (_, Standing::Asking(_)) if let Some(name) = asking => {
            (IconKind::Symbol { name }, ThemeToken::Warning)
        }
        (Some(color), _) => (IconKind::Spinner, color),
        (None, Standing::Running) => (IconKind::Symbol { name: RUNNING_ICON }, ThemeToken::Muted),
        (None, Standing::Stopped) => (IconKind::Symbol { name: STOPPED_ICON }, ThemeToken::Muted),
        (None, _) => return None,
    };
    Some(Mark {
        color,
        icon: Some(icon),
        meaning: standing.meaning().to_string(),
        text: standing.label().to_string(),
    })
}

/// Status mark for a terminal entry; `None` when idle.
fn terminal_mark(ran: Ran) -> Option<Mark> {
    let (icon, text, color, meaning) = match ran {
        Ran::Failed(code) => (
            IconKind::Symbol { name: FAILED_ICON },
            format!("exit {code}"),
            ThemeToken::Danger,
            format!("Its last command failed with exit code {code}"),
        ),
        Ran::Finished => (
            IconKind::Symbol { name: DONE_ICON },
            DONE.to_string(),
            ThemeToken::Muted,
            "Its last command finished".to_string(),
        ),
        Ran::Idle => return None,
        Ran::Running => (
            IconKind::Spinner,
            RUNNING.to_string(),
            ThemeToken::Busy,
            "Running".to_string(),
        ),
        Ran::Waiting => (
            IconKind::Symbol { name: WAITING_ICON },
            WAITING.to_string(),
            ThemeToken::Warning,
            "Waiting for password".to_string(),
        ),
    };
    Some(Mark {
        color,
        icon: Some(icon),
        meaning,
        text,
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use winter_model::input::KeyCode;

    use super::*;

    fn agent(branch: &str) -> Agent {
        Agent {
            base: Some("main".to_string()),
            branch: branch.to_string(),
            kind: "claude".to_string(),
            running: true,
            worktree: PathBuf::from("/src/app.worktrees").join(branch),
        }
    }

    fn managed(branch: &str, standing: Standing) -> Managed {
        Managed {
            agent: agent(branch),
            background: Background::default(),
            place: None,
            subagents: Subagents::default(),
            standing,
            task: None,
            unread: false,
        }
    }

    fn terminal(tab: u64, task: &str, ran: Ran, workspace: Option<&str>) -> TerminalEntry {
        TerminalEntry {
            floating: false,
            folder: Some("/src/app".to_string()),
            last: None,
            place: None,
            program: None,
            ran,
            task: task.to_string(),
            terminal: BufferId(tab),
            workspace: workspace.map(str::to_string),
        }
    }

    fn by_hand(terminal: BufferId) -> Detected {
        Detected {
            agent: "claude".to_string(),
            background: Background::default(),
            subagents: Subagents::default(),
            folder: Some("/src/app".to_string()),
            place: None,
            standing: Standing::Waiting,
            task: Some("Refactor the parser".to_string()),
            terminal,
            unread: false,
        }
    }

    fn filled() -> SessionsView {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_agents(vec![
            managed("agent/claude-1", Standing::Working),
            managed("agent/codex-1", Standing::Waiting),
        ]);
        view.set_detected(vec![by_hand(BufferId(3))]);
        view.set_terminals(vec![
            terminal(1, "cargo test", Ran::Running, None),
            terminal(2, "make lint", Ran::Failed(2), None),
            terminal(4, "zsh", Ran::Idle, Some("notes")),
        ]);
        view
    }

    fn labels(view: &SessionsView) -> Vec<(String, bool, usize)> {
        view.list
            .rows
            .iter()
            .map(|row| (row.label.clone(), row.heading, row.depth))
            .collect()
    }

    fn background(name: &str) -> BackgroundEntry {
        BackgroundEntry {
            command: "npm run dev".to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn test_a_session_no_tab_shows_is_listed_last_attached_on_open_and_ended_by_x() {
        let mut view = filled();
        view.set_background(vec![background("term-1-0"), background("build")]);
        let rows = labels(&view);
        let heading = rows
            .iter()
            .position(|(label, heading, _)| *heading && label == BACKGROUND_HEADING)
            .expect("its own section");
        assert_eq!(
            rows[heading + 1..]
                .iter()
                .map(|(label, _, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["term-1-0", "build"],
            "after the terminals, in order"
        );
        let first_background = view.first_background_key();
        view.list.select_key(first_background + 1, false);
        view.act(ListAct::Open);
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::AttachSession("build".to_string()))
        );
        view.own_key(&Key::plain(KeyCode::Char('x')));
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::AskEndSession("build".to_string())),
            "x ends it, once asked"
        );
        view.own_key(&Key::plain(KeyCode::Char('m')));
        assert_eq!(
            view.take_request(),
            None,
            "an agent's other keys do nothing"
        );
    }

    #[test]
    fn test_out_of_sight_it_watches_and_ticks_for_nothing() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.on_hidden();
        assert!(!view.watch.is_watching());
        assert_eq!(view.next_tick(), None);
    }

    #[test]
    fn test_floating_terminals_get_a_group_of_their_own_after_every_workspace() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        let mut floating = terminal(1, "make install", Ran::Running, None);
        floating.floating = true;
        view.set_terminals(vec![
            floating,
            terminal(2, "parked", Ran::Idle, Some("other")),
            terminal(3, "shown", Ran::Idle, None),
        ]);
        let headings: Vec<&str> = view
            .list
            .rows
            .iter()
            .filter(|row| row.heading)
            .map(|row| row.label.as_str())
            .collect();
        assert_eq!(headings, [TERMINALS_HEADING, "other", FLOATING_HEADING]);
        let last = view.entries().last().expect("three terminals");
        assert_eq!(last.task, "make install", "the Floating group comes last");
    }

    #[test]
    fn test_cards_go_in_the_order_of_their_tabs_those_with_none_last() {
        let place = |pane, tab| Some(TabPlace { pane, tab });
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        let mut entries = vec![
            terminal(1, "parked", Ran::Idle, Some("other")),
            terminal(2, "second pane", Ran::Idle, None),
            terminal(3, "first pane, tab 2", Ran::Idle, None),
            terminal(4, "first pane, tab 1", Ran::Idle, None),
        ];
        entries[1].place = place(2, 1);
        entries[2].place = place(1, 2);
        entries[3].place = place(1, 1);
        view.set_terminals(entries);
        let order: Vec<&str> = view
            .entries()
            .iter()
            .map(|entry| entry.task.as_str())
            .collect();
        assert_eq!(
            order,
            [
                "first pane, tab 1",
                "first pane, tab 2",
                "second pane",
                "parked"
            ]
        );

        let mut agents = vec![
            managed("agent/stopped", Standing::Stopped),
            managed("agent/open", Standing::Working),
        ];
        agents[1].place = place(1, 3);
        view.set_agents(agents);
        let branches: Vec<&str> = view
            .managed()
            .iter()
            .map(|managed| managed.agent.branch.as_str())
            .collect();
        assert_eq!(
            branches,
            ["agent/open", "agent/stopped"],
            "one with no tab after"
        );
    }

    #[test]
    fn test_an_agent_asking_shows_what_it_asks_as_a_bundled_symbol_seen_or_not() {
        for (_, kind) in AskKind::NAMED {
            let standing = Standing::Asking(kind);
            let name = standing.asking_symbol().expect("a symbol for each kind");
            let symbol = IconKind::Symbol { name };
            assert!(icons::name_for(&symbol).is_some(), "{name} is bundled");
            for unread in [false, true] {
                let mark = agent_mark(standing, unread).expect("a mark");
                assert_eq!(mark.icon, Some(IconKind::Symbol { name }));
                assert_eq!(mark.color, ThemeToken::Warning);
                assert_eq!(mark.meaning, standing.meaning());
            }
        }
    }

    #[test]
    fn test_a_card_waiting_on_its_shells_spins_as_its_tab_does_seen_or_not() {
        for unread in [false, true] {
            let shells = agent_mark(Standing::Background, unread).expect("a mark");
            assert_eq!(shells.icon, Some(IconKind::Spinner), "unread: {unread}");
            assert_eq!(Some(shells.color), Standing::Background.spinner());
        }
        let done = agent_mark(Standing::Waiting, true).expect("a mark");
        assert_eq!(done.color, ThemeToken::Accent, "the dot, once nothing runs");
    }

    #[test]
    fn test_a_spinner_at_work_is_lit_in_the_busy_color_and_a_card_at_rest_is_not() {
        assert_eq!(
            agent_mark(Standing::Working, false).map(|mark| mark.color),
            Some(ThemeToken::Busy)
        );
        assert_eq!(
            terminal_mark(Ran::Running).map(|mark| mark.color),
            Some(ThemeToken::Busy)
        );
        assert_ne!(
            agent_mark(Standing::Running, false).map(|mark| mark.color),
            Some(ThemeToken::Busy)
        );
        assert_ne!(
            terminal_mark(Ran::Finished).map(|mark| mark.color),
            Some(ThemeToken::Busy)
        );
    }

    #[test]
    fn test_background_shells_show_once_the_agent_stops_working() {
        let commands = || vec!["npm run dev".to_string(), "cargo watch".to_string()];
        let waiting = Background::of(Standing::Waiting, commands());
        assert_eq!(waiting.commands.len(), 2);
        assert_eq!(
            waiting.note,
            format!("{SHELLS_NOTE}: npm run dev, cargo watch")
        );
        assert_eq!(waiting.summary, format!("2 {SHELLS} {SHELLS_WHERE}"));
        let one = Background::of(Standing::Waiting, vec!["npm run dev".to_string()]);
        assert_eq!(one.summary, format!("1 {SHELL} {SHELLS_WHERE}"));
        assert!(
            Background::of(Standing::Working, commands()).is_empty(),
            "its own command looks the same while it works"
        );
    }

    #[test]
    fn test_a_digit_selects_the_card_it_numbers_and_0_the_last() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_terminals(vec![
            terminal(3, "zsh", Ran::Idle, None),
            terminal(4, "make dev", Ran::Running, None),
            terminal(5, "htop", Ran::Running, None),
        ]);
        let first = view.first_terminal_key();
        assert_eq!(view.number_of(first + 1), Some(2), "headings go unnumbered");
        let digit = |view: &mut SessionsView, ch| {
            view.own_key(&Key::plain(KeyCode::Char(ch)));
            assert_eq!(
                view.take_request(),
                None,
                "selected, the keyboard staying here"
            );
            view.selected_key()
        };
        assert_eq!(digit(&mut view, '2'), Some(first + 1));
        assert_eq!(digit(&mut view, '0'), Some(first + 2), "the last");
        assert_eq!(
            digit(&mut view, '9'),
            Some(first + 2),
            "no ninth card: left where it was"
        );
    }

    #[test]
    fn test_a_card_s_tooltip_says_where_its_tab_is() {
        let mut entry = terminal(3, "cargo test", Ran::Running, None);
        entry.place = Some(TabPlace { pane: 2, tab: 1 });
        let row = terminal_row(0, &entry, 80, Some("winter-term".to_string()));
        assert_eq!(
            row.tooltip.as_deref(),
            Some("cargo test \u{00b7} winter-term\n/src/app\nPane 2, tab 1")
        );
    }

    #[test]
    fn test_background_subagents_are_watched_only_while_shown_and_said_on_the_card() {
        let project = std::env::temp_dir().join(format!("winter-claude-{}", std::process::id()));
        std::fs::create_dir_all(&project).expect("a project folder");
        let mut detected = by_hand(BufferId(5));
        detected.subagents = Subagents::new(
            Some(project.clone()),
            vec!["Draft the spec".to_string()],
            Some(SystemTime::now() + std::time::Duration::from_secs(60)),
        );
        let mut view = SessionsView::default();
        view.set_detected(vec![detected.clone()]);
        assert!(
            view.subagent_watches.is_empty(),
            "out of sight, nothing watched"
        );
        assert_eq!(view.next_tick(), None, "nor ticked");

        let _ = view.on_shown();
        view.set_detected(vec![detected]);
        assert!(view.subagent_watches.contains_key(&project));
        assert!(
            view.next_tick().is_some(),
            "looked at again once it goes quiet"
        );
        let drawn = misty::testing::drawn_text(&super::super::tests::drawn_view(view));
        assert!(
            drawn
                .iter()
                .any(|line| line == "1 agent running in the background"),
            "{drawn:?}"
        );

        let mut hidden = SessionsView::default();
        let _ = hidden.on_shown();
        hidden.on_hidden();
        assert!(hidden.subagent_watches.is_empty());
        assert_eq!(hidden.next_tick(), None);
        let _ = std::fs::remove_dir_all(project);
    }

    #[test]
    fn test_a_card_names_the_git_project_its_folder_is_in() {
        let repo = std::env::temp_dir().join(format!("winter-sessions-{}", std::process::id()));
        std::fs::create_dir_all(repo.join(".git")).expect("a repository");
        std::fs::create_dir_all(repo.join("src")).expect("a folder in it");
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        let mut inside = terminal(7, "cargo test", Ran::Running, None);
        inside.folder = Some(repo.join("src").display().to_string());
        let mut outside = terminal(8, "htop", Ran::Running, None);
        outside.folder = Some(std::env::temp_dir().display().to_string());
        view.set_terminals(vec![inside, outside]);
        let name = repo
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let details: Vec<Option<String>> = view
            .list
            .rows
            .iter()
            .filter(|row| !row.heading)
            .map(|row| row.detail.clone())
            .collect();
        assert_eq!(details, [name, None], "none outside a repository");
        let _ = std::fs::remove_dir_all(repo);
    }

    #[test]
    fn test_coming_into_sight_asks_for_sessions_once() {
        let mut view = SessionsView::default();
        assert!(!view.take_stale(), "out of sight, nothing");
        let _ = view.on_shown();
        assert!(view.take_stale());
        assert!(!view.take_stale(), "once");
    }

    #[test]
    fn test_enter_opens_managed_agent_or_terminal_and_agent_keys_act_only_on_managed() {
        let mut view = filled();
        view.list.select_key(KEYS_PER_AGENT, false);
        view.act(ListAct::Open);
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::Open(agent("agent/codex-1")))
        );
        view.own_key(&Key::plain(KeyCode::Char('m')));
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::Act(
                AgentAction::Merge,
                agent("agent/codex-1")
            ))
        );
        assert_eq!(view.take_request(), None, "taken once");

        let first_detected = 2 * KEYS_PER_AGENT;
        view.list.select_key(first_detected, false);
        view.act(ListAct::Open);
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::ShowTerminal(BufferId(3)))
        );
        view.own_key(&Key::plain(KeyCode::Char('m')));
        assert_eq!(
            view.take_request(),
            None,
            "hand-started agent has no branch"
        );

        let first_terminal = 3 * KEYS_PER_AGENT;
        view.list.select_key(first_terminal + 2, false);
        view.act(ListAct::Open);
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::ShowTerminal(BufferId(4)))
        );
        view.own_key(&Key::plain(KeyCode::Char('m')));
        assert_eq!(view.take_request(), None, "plain terminal has no branch");
    }

    #[test]
    fn test_the_cursor_steps_from_agent_to_agent_and_nothing_folds() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_agents(vec![
            managed("agent/claude-1", Standing::Working),
            managed("agent/codex-1", Standing::Waiting),
        ]);
        let shown: Vec<String> = labels(&view).into_iter().map(|(label, ..)| label).collect();
        assert_eq!(
            shown,
            [AGENTS_HEADING, "agent/claude-1", "agent/codex-1"],
            "a card's details take no cursor of their own"
        );
        view.list.select_key(0, false);
        view.act(ListAct::Collapse);
        assert_eq!(labels(&view).len(), shown.len(), "h folds nothing away");
    }

    #[test]
    fn test_a_card_shows_its_details_with_nothing_to_fold() {
        let shown = || {
            let mut view = SessionsView::default();
            let _ = view.on_shown();
            view.set_agents(vec![managed("agent/claude-1", Standing::Working)]);
            let mut detected = by_hand(BufferId(5));
            detected.folder = None;
            view.set_detected(vec![detected]);
            view
        };
        let drawn = misty::testing::drawn_text(&super::super::tests::drawn_view(shown()));
        assert!(
            drawn.iter().any(|line| line == "main"),
            "its base branch: {drawn:?}"
        );
        assert!(
            drawn.iter().any(|line| line == "Refactor the parser"),
            "a hand-started agent's task, with no folder: {drawn:?}"
        );
        let arrows = [super::super::OPEN_MARK, super::super::CLOSED_MARK];
        assert!(
            !drawn.iter().any(|line| arrows.contains(&line.as_str())),
            "{drawn:?}"
        );
        let (unnamed, unlit) = super::super::tests::control_faults_in(shown());
        assert!(
            unnamed.is_empty() && unlit.is_empty(),
            "{unnamed:?} {unlit:?}"
        );
    }

    #[test]
    fn test_a_terminal_s_last_command_and_how_it_went_sit_under_its_name() {
        let mut idle = terminal(3, "zsh", Ran::Failed(1), None);
        idle.last = Some("cargo test".to_string());
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_terminals(vec![idle, terminal(4, "make dev", Ran::Running, None)]);
        let drawn = misty::testing::drawn_text(&super::super::tests::drawn_view(view));
        let at = |words: &str| {
            drawn
                .iter()
                .position(|line| line == words)
                .unwrap_or_else(|| panic!("{words:?} in {drawn:?}"))
        };
        assert_eq!(
            [at("zsh") - 1, at("zsh") + 1, at("zsh") + 2],
            [at("1:"), at("/src/app"), at("cargo test")],
            "its number before its name, then its folder and what it ran last under it: \
             {drawn:?}"
        );
        assert_ne!(
            drawn.get(at("make dev") + 1).map(String::as_str),
            Some("/src/app"),
            "a command running is marked beside the name: {drawn:?}"
        );
    }

    #[test]
    fn test_a_terminal_card_gaining_its_last_command_draws_again() {
        // Regression: the card's lines went from two to three, and misty
        // stopped the view, its icon having no id to keep its state by.
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_terminals(vec![terminal(3, "sleep 4", Ran::Running, None)]);
        let mut page = super::super::PanelPage::new(view);
        let window = misty::testing::TestWindow::new(320, 600);
        winter_model::editor::test_support::drawn(&mut page, &window);
        let mut done = terminal(3, "zsh", Ran::Finished, None);
        done.last = Some("sleep 4".to_string());
        page.state_mut().set_terminals(vec![done]);
        let drawn = winter_model::editor::test_support::drawn(&mut page, &window);
        assert!(
            misty::testing::drawn_text(&drawn).contains(&"sleep 4".to_string()),
            "drawn again, with what it ran"
        );
    }

    #[test]
    fn test_one_click_on_a_card_selects_it_and_shows_its_tab() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_terminals(vec![terminal(7, "cargo test", Ran::Running, None)]);
        let key = view.first_terminal_key();
        view.click_terminal(key, BufferId(7));
        assert_eq!(view.selected_key(), Some(key));
        assert_eq!(
            view.take_request(),
            Some(AgentRequest::ShowTerminal(BufferId(7)))
        );
    }

    #[test]
    fn test_a_waiting_agent_wears_a_dot_until_its_tab_is_seen_then_nothing() {
        let unread = agent_mark(Standing::Waiting, true).expect("a mark");
        assert_eq!(unread.text, UNREAD_DOT);
        assert_eq!(unread.color, ThemeToken::Accent, "as its tab's dot");
        assert_eq!(agent_mark(Standing::Waiting, false), None, "seen: cleared");
    }

    #[test]
    fn test_one_click_shows_a_running_agent_but_a_stopped_one_needs_two() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        let mut stopped = managed("agent/claude-2", Standing::Stopped);
        stopped.agent.running = false;
        view.set_agents(vec![managed("agent/claude-1", Standing::Working), stopped]);
        let opened = |request: Option<AgentRequest>| match request {
            Some(AgentRequest::Open(agent)) => Some(agent.branch),
            _ => None,
        };
        view.click_agent(0, 1);
        assert_eq!(
            opened(view.take_request()).as_deref(),
            Some("agent/claude-1")
        );
        view.click_agent(KEYS_PER_AGENT, 1);
        assert_eq!(view.take_request(), None, "a stray click starts nothing");
        assert_eq!(view.selected_key(), Some(KEYS_PER_AGENT), "but selects it");
        view.click_agent(KEYS_PER_AGENT, DOUBLE_CLICK);
        assert_eq!(
            opened(view.take_request()).as_deref(),
            Some("agent/claude-2")
        );
    }

    #[test]
    fn test_parked_workspaces_group_under_their_own_headings() {
        let view = filled();
        let headings: Vec<(&str, Option<&str>)> = view
            .list
            .rows
            .iter()
            .filter(|row| row.heading)
            .map(|row| (row.label.as_str(), row.detail.as_deref()))
            .collect();
        assert_eq!(
            headings,
            [
                (AGENTS_HEADING, Some("3")),
                (TERMINALS_HEADING, Some("2")),
                ("notes", Some("1")),
            ]
        );
    }

    #[test]
    fn test_a_path_is_shortened_from_the_left_only_as_far_as_its_width_needs() {
        let path = "~/Workspace/apps/winter-term";
        assert_eq!(fit_path(path, 40), path, "room for all of it");
        assert_eq!(fit_path(path, 20), "~/W/apps/winter-term");
        assert_eq!(fit_path(path, 17), "~/W/a/winter-term");
        assert_eq!(
            fit_path(path, 5),
            "~/W/a/winter-term",
            "the last kept whole"
        );
        assert_eq!(fit_path("~/.config/winter-term", 0), "~/.c/winter-term");
        assert_eq!(fit_path("/srv/app", 0), "/s/app");
        assert_eq!(fit_path("~", 0), "~");
        assert_eq!(fit_path("/", 0), "/");
    }

    #[test]
    fn test_a_wider_panel_shows_more_of_each_path() {
        let mut view = filled();
        let subtitle = |view: &SessionsView| view.list.rows[1].subtitle.clone();
        view.fit(10, 60);
        assert_eq!(
            subtitle(&view).as_deref(),
            Some("/src/app.worktrees/agent/claude-1")
        );
        view.fit(10, 20);
        assert_eq!(subtitle(&view).as_deref(), Some("/s/a/a/claude-1"));
    }

    #[test]
    fn test_rows_coming_and_going_keep_each_icon_its_own() {
        let mut page = super::super::PanelPage::new(SessionsView::default());
        let window = misty::testing::TestWindow::new(400, 600);
        let _ = page.state_mut().on_shown();
        winter_model::editor::test_support::drawn(&mut page, &window);
        page.state_mut().set_agents(vec![
            managed("agent/claude-1", Standing::Working),
            managed("agent/codex-1", Standing::Waiting),
        ]);
        page.state_mut()
            .set_terminals(vec![terminal(7, "cargo test", Ran::Running, None)]);
        winter_model::editor::test_support::drawn(&mut page, &window);
        page.state_mut().set_terminals(Vec::new());
        winter_model::editor::test_support::drawn(&mut page, &window);
    }

    #[test]
    fn test_every_state_is_drawn_as_a_bundled_icon() {
        let standings = [Standing::Running, Standing::Stopped, Standing::Working];
        let marks = standings
            .into_iter()
            .filter_map(|standing| agent_mark(standing, false));
        for mark in marks {
            if mark.icon == Some(IconKind::Spinner) {
                continue;
            }
            let name = mark.icon.as_ref().and_then(crate::icons::name_for);
            assert!(
                name.as_deref().is_some_and(crate::icons::contains),
                "{} has no bundled icon: {name:?}",
                mark.meaning
            );
        }
        let rans = [Ran::Failed(2), Ran::Finished, Ran::Running, Ran::Waiting];
        for mark in rans.into_iter().filter_map(terminal_mark) {
            if mark.icon == Some(IconKind::Spinner) {
                continue;
            }
            let name = mark.icon.as_ref().and_then(crate::icons::name_for);
            assert!(
                name.as_deref().is_some_and(crate::icons::contains),
                "{} has no bundled icon: {name:?}",
                mark.meaning
            );
        }
        for icon in [
            ACTION_DISCARD_ICON,
            ACTION_MERGE_ICON,
            ACTION_REVIEW_ICON,
            ACTION_STOP_ICON,
            AGENT_FALLBACK_ICON,
            BASE_ICON,
            TASK_ICON,
            TERMINAL_ICON,
        ] {
            let name = crate::icons::name_for(&IconKind::Symbol { name: icon });
            assert!(
                name.as_deref().is_some_and(crate::icons::contains),
                "{icon} has no bundled icon: {name:?}"
            );
        }
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut view = SessionsView::default();
        let _ = view.on_shown();
        view.set_agents(vec![managed("agent/claude-1", Standing::Working)]);
        view.set_detected(vec![by_hand(BufferId(3))]);
        view.set_terminals(vec![terminal(1, "cargo test", Ran::Running, None)]);
        let (unnamed, unlit) = super::super::tests::control_faults_in(view);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }

    #[test]
    fn test_spinner_ticks_only_while_shown_and_active() {
        let mut view = SessionsView::default();
        view.set_agents(vec![managed("agent/claude-1", Standing::Working)]);
        assert_eq!(view.next_tick(), None, "hidden view never ticks");
        let _ = view.on_shown();
        assert!(view.next_tick().is_some(), "shown working agent spins");
        view.set_agents(vec![managed("agent/claude-1", Standing::Waiting)]);
        assert_eq!(view.next_tick(), None, "waiting agent stops spinning");
        view.set_terminals(vec![terminal(1, "cargo test", Ran::Running, None)]);
        assert!(view.next_tick().is_some(), "running terminal spins");
        view.set_terminals(vec![terminal(1, "cargo test", Ran::Finished, None)]);
        assert_eq!(view.next_tick(), None, "finished terminal stops spinning");
    }
}

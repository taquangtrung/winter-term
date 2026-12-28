//! How each agent stands (see `docs/design/agent-workspace.md`, "Agent
//! status"): working, waiting for you, or stopped. The agent's own hook says
//! so best, through `winter agent report`; a bell or a desktop-notification
//! sequence from a terminal already known to run an agent says it waits.
//! Whether an agent runs at all, its terminal's processes say, on every
//! output (`App::note_agent_presence`): an agent is known by the program in
//! its terminal's foreground (one `settings.darl` names), by the tab's own
//! program, or by its mux session (`agent-…`), and one seen gone stops
//! whatever its hooks said. `App::runs_agent` is the one answer every check
//! reads. Without hooks, the title tells how it stands: one led by a spinner
//! glyph says it is working, any other that it waits.
//! A working agent's tab spins, and one that starts waiting out of sight
//! (its tab not shown, or the window in the background) carries the attention
//! dot until its tab is seen.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use winter_emulator::Grid;
use winter_model::layout::TabId;
use winter_model::path::abbreviate_home;

use super::super::App;
use super::super::editor::buffers::{BufferId, Owner};
use super::super::notice::WindowNotice;
use super::model::{Background, Detected, Standing};
use super::{record, subagents};
use crate::config::AgentKind;
use crate::control::{AgentReport, AgentState, AskKind};

// ========================================================================
// Constants
// ========================================================================

/// The braille patterns, from which command-line spinners draw their
/// frames (`⠋⠙⠹⠸…`).
const SPINNER_FIRST: char = '\u{2800}';
const SPINNER_LAST: char = '\u{28ff}';

/// The glyphs Claude Code's spinner cycles through on its screen
/// (`✻ Thinking…`), `✳` on macOS and a plain `*` elsewhere, and what ends
/// the word after one only while it works: done, the line says
/// `✻ Worked for 12s`. A frame missing here reads as waiting each time it
/// comes round, so the agent flickers between the two.
const STAR_SPINNER: [char; 7] = ['·', '✢', '*', '✳', '✶', '✻', '✽'];
const WORKING_MARK: char = '…';

/// The box-drawing characters, which a spinner set in a border (`── ⠋
/// Working ──`, as pi draws) comes after.
const BOX_FIRST: char = '\u{2500}';
const BOX_LAST: char = '\u{257f}';

/// The braille pattern with no dots, a blank some programs fill with, never
/// a spinner's frame on the screen.
const SPINNER_BLANK: char = '\u{2800}';

/// Prefix glyphs that may lead a nested subagent or step line before its
/// spinner (`  ↳ ⠋ Subagent`).
const LINE_PREFIX: [char; 2] = ['↳', '•'];

// ========================================================================
// Data Structures
// ========================================================================

/// How the agent in each terminal that runs one stands, by its terminal:
/// shown or buried, it stands as it did.
#[derive(Debug, Default)]
pub(in crate::window) struct AgentStates {
    /// The terminals whose agents ask for permission and have shown the
    /// prompt since, their spinners gone: one spinning again was answered.
    prompted: HashSet<BufferId>,
    /// The terminals whose agents report through their hooks, which the
    /// title then never overrules.
    reporting: HashSet<BufferId>,
    /// The terminals a restore brought back, their programs running, until
    /// the first word of what runs in them: an agent found then is one that
    /// ran before the reload, and keeps its tab's place.
    settled: HashSet<BufferId>,
    states: HashMap<BufferId, AgentState>,
    /// The terminals whose agents started waiting out of sight and have not
    /// been seen since, which carry the attention dot.
    unseen: HashSet<BufferId>,
}

// ========================================================================
// AgentStates Implementations
// ========================================================================

impl AgentStates {
    /// How the agent in `terminal` stands, if it runs one known to Winter.
    pub(in crate::window) fn of(&self, terminal: BufferId) -> Option<AgentState> {
        self.states.get(&terminal).copied()
    }

    /// Whether the agent in `terminal` waits for you and has not been seen
    /// since it started.
    pub(in crate::window) fn unseen(&self, terminal: BufferId) -> bool {
        self.unseen.contains(&terminal)
    }

    /// Forget the agent in `terminal`, let go of.
    pub(in crate::window) fn forget(&mut self, terminal: BufferId) {
        self.prompted.remove(&terminal);
        self.reporting.remove(&terminal);
        self.states.remove(&terminal);
        self.unseen.remove(&terminal);
    }

    /// Every terminal a record is kept for.
    #[cfg(test)]
    pub(in crate::window) fn terminals(&self) -> Vec<BufferId> {
        let states = self
            .states
            .keys()
            .chain(&self.prompted)
            .chain(&self.reporting)
            .chain(&self.unseen);
        states.copied().collect()
    }
}

// ========================================================================
// App: agent status
// ========================================================================

impl App {
    /// Take in `report`, from the hook of an agent in one of this window's
    /// terminals: the one whose shell is among the reporter's ancestors, else
    /// the one showing the session it came from, for a session run apart
    /// from its terminal (see [`crate::agent_jobs`]).
    pub(in crate::window) fn take_agent_report(&mut self, report: &AgentReport) {
        let terminal = self
            .open_tabs
            .terminals()
            .find(|(_, terminal)| {
                terminal
                    .child_pid()
                    .is_some_and(|pid| report.ancestors.contains(&pid))
            })
            .map(|(terminal, _)| terminal)
            .or_else(|| {
                let dir = crate::agent_jobs::claude_sessions()?;
                self.terminal_showing_job(dir, &report.ancestors)
            });
        if let Some(terminal) = terminal {
            self.take_hook_state(terminal, report.state);
        }
    }

    /// The terminal whose foreground program is the client attached to the
    /// session among `ancestors`, as Claude Code's process files in `dir`
    /// link them by the session's job.
    fn terminal_showing_job(&self, dir: &Path, ancestors: &[u32]) -> Option<BufferId> {
        let job = crate::agent_jobs::session_job(dir, ancestors)?;
        self.open_tabs
            .terminals()
            .find(|(_, terminal)| {
                terminal
                    .foreground_pid()
                    .and_then(|pid| crate::agent_jobs::parked_job(dir, pid))
                    .is_some_and(|parked| parked == job)
            })
            .map(|(terminal, _)| terminal)
    }

    /// `state`, as the hook of the agent in `terminal` reports it: through
    /// `winter agent report`, or the mux server passing that on. Claude Code
    /// asks permission for the tool that asks a question or a plan, after
    /// saying so: what it asks stays the question or the plan.
    pub(in crate::window) fn take_hook_state(&mut self, terminal: BufferId, state: AgentState) {
        self.tabs.agents.reporting.insert(terminal);
        let asked = matches!(
            self.tabs.agents.of(terminal),
            Some(AgentState::Asking(AskKind::Question | AskKind::Plan))
        );
        if asked && state == AgentState::Asking(AskKind::Permission) {
            return;
        }
        self.set_agent_state(terminal, state);
    }

    /// `Agent: Install Hooks`: add Winter's hooks to the settings of the
    /// agents run here, as `winter agent install-hooks` does, saying what
    /// was done. A Claude Code already running hears of them once
    /// restarted.
    pub(in crate::window) fn install_agent_hooks(&mut self) {
        let installed = winter_base::paths::home_dir()
            .ok_or_else(|| "no home directory to find the agents' settings in".to_string())
            .and_then(|home| crate::agent_hooks::install(&home));
        self.notify(match installed {
            Ok(installed) => WindowNotice::HooksInstalled(installed.to_string()),
            Err(why) => WindowNotice::HooksNotInstalled(why),
        });
    }

    /// What `terminal`'s new `title` says of the agent running in it,
    /// where its hooks do not report: a spinner leading it says it works,
    /// any other title that it waits. Whether one runs at all is
    /// [`Self::note_agent_presence`]'s to say.
    pub(in crate::window) fn note_agent_title(&mut self, terminal: BufferId, title: &str) {
        if self.tabs.agents.reporting.contains(&terminal) || !self.runs_agent(terminal) {
            return;
        }
        let Some(term) = self.open_tabs.terminal_of(terminal) else {
            return;
        };
        let state = match screen_spinning(term.grid()) {
            true => AgentState::Working,
            false => title_state(title),
        };
        self.set_agent_state(terminal, state);
    }

    /// Whether an agent runs in `terminal`, the one answer every check
    /// reads: one taken in and not stopped since.
    pub(in crate::window) fn runs_agent(&self, terminal: BufferId) -> bool {
        self.tabs
            .agents
            .of(terminal)
            .is_some_and(|state| state != AgentState::Stopped)
    }

    /// Whether an agent runs in `terminal`, as the terminal itself can say:
    /// its own program is one (a managed agent's mux session, or a tab
    /// started on an agent), or the program in its foreground or one that
    /// started under it is one `settings.darl` offers. `None` where the
    /// processes cannot be read, which leaves it to the hooks.
    fn agent_seen(&self, terminal: BufferId) -> Option<bool> {
        let term = self.open_tabs.terminal_of(terminal)?;
        let managed = term
            .mux_session()
            .is_some_and(|session| session.starts_with(record::SESSION_PREFIX));
        let own = Path::new(term.shell_command())
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| self.agent_kind_of_program(name).is_some());
        if managed || own {
            return Some(true);
        }
        if !term.reads_processes() {
            return None;
        }
        Some(self.agent_kind_in(&term.title_facts().programs).is_some())
    }

    /// Keep what Winter knows of `terminal` true to what runs in it: an
    /// agent seen to start is taken in, without a notice, as its screen
    /// and title say it stands; one seen gone stops, whatever its hooks
    /// last said, as one that crashed says nothing. Called on every
    /// output, and so on every program starting or ending.
    pub(in crate::window) fn note_agent_presence(&mut self, terminal: BufferId) {
        let Some(seen) = self.agent_seen(terminal) else {
            return;
        };
        match (seen, self.tabs.agents.of(terminal)) {
            (true, None | Some(AgentState::Stopped)) => {
                let state = self.screen_state(terminal);
                match self.tabs.agents.of(terminal) {
                    Some(_) => self.set_agent_state(terminal, state),
                    None => self.take_in_agent(terminal, state),
                }
            }
            (false, Some(state)) if state != AgentState::Stopped => {
                self.set_agent_state(terminal, AgentState::Stopped);
            }
            // No agent ran here through the reload: one started later is
            // new, and takes its place among the agents. A tab the session
            // kept as an agent's stops counting as one.
            (false, None) if self.tabs.agents.settled.remove(&terminal) => {
                self.mark_agent_tab(terminal, false);
            }
            _ => {}
        }
    }

    /// How the agent in `terminal` stands as its screen and title say:
    /// working while a line is led by a spinner, else as its title says.
    fn screen_state(&self, terminal: BufferId) -> AgentState {
        let spinning = self
            .open_tabs
            .terminal_of(terminal)
            .is_some_and(|term| screen_spinning(term.grid()));
        match spinning {
            true => AgentState::Working,
            false => title_state(
                self.tabs
                    .program_title(Owner::Buffer(terminal))
                    .unwrap_or_default(),
            ),
        }
    }

    /// Take in the agent first seen in `terminal`, standing at `state`, as
    /// a title first seen is: without a notice.
    fn take_in_agent(&mut self, terminal: BufferId, state: AgentState) {
        self.tabs.agents.states.insert(terminal, state);
        self.mark_agent_tab(terminal, true);
        self.dirty = true;
        self.sync_live_views();
    }

    /// Note what runs in each of the window's terminals (see
    /// [`Self::note_agent_presence`]) where no output may have said it yet:
    /// an agent waiting at its prompt prints nothing, and after a reload
    /// the window knows of none.
    pub(in crate::window) fn note_every_agent_presence(&mut self) {
        let terminals: Vec<BufferId> = self.open_tabs.terminals().map(|(id, _)| id).collect();
        for terminal in terminals {
            self.note_agent_presence(terminal);
        }
    }

    /// Tell the layout whether `terminal`'s tab runs an agent, for
    /// `tabs { new-tab = "smart" }` to keep it at the front of its strip;
    /// one that ran through a reload keeps its place.
    fn mark_agent_tab(&mut self, terminal: BufferId, agent: bool) {
        let arrange = !self.tabs.agents.settled.remove(&terminal);
        if let Some(tab) = self.open_tabs.tab_of(terminal) {
            self.layout_mut().set_agent(tab, agent, arrange);
        }
    }

    /// Note that a restore brought `terminal` back with its program
    /// running, so an agent found in it keeps its tab's place.
    pub(in crate::window) fn settle_restored_terminal(&mut self, terminal: BufferId) {
        self.tabs.agents.settled.insert(terminal);
    }

    /// What the agent in `terminal` is doing, as its title says.
    pub(in crate::window) fn agent_task(&self, terminal: BufferId) -> Option<String> {
        task_of(self.tabs.program_title(Owner::Buffer(terminal))?)
    }

    /// How the agent in the terminal tab `tab` shows stands: see
    /// [`Self::terminal_standing`]. `None` for any other tab.
    pub(in crate::window) fn tab_standing(&self, tab: TabId) -> Option<Standing> {
        self.terminal_standing(self.open_tabs.buffer_of(&tab)?)
    }

    /// How the agent in `terminal` stands, the one answer every view shows:
    /// as its hook or title last said, waiting on background work while it
    /// waits with shells or subagents left running (as the spinners and the
    /// subagents' folders last said); `None` for a terminal running no
    /// agent, or a stopped one.
    pub(in crate::window) fn terminal_standing(&self, terminal: BufferId) -> Option<Standing> {
        match self.tabs.agents.of(terminal)? {
            AgentState::Asking(kind) => Some(Standing::Asking(kind)),
            AgentState::Working => Some(Standing::Working),
            AgentState::Waiting
                if self.busy.background.contains_key(&terminal)
                    || !self.subagents.of(terminal).is_empty() =>
            {
                Some(Standing::Background)
            }
            AgentState::Waiting => Some(Standing::Waiting),
            AgentState::Stopped => None,
        }
    }

    /// Follow the subagents of every agent running Claude at `now`, for
    /// every view to show whether or not the Sessions sidebar is open:
    /// when the window is next to look.
    pub(in crate::window) fn follow_subagents(&mut self, now: Instant) -> Option<Instant> {
        let agents: HashMap<BufferId, PathBuf> = subagents::home()
            .map(|home| {
                self.tabs
                    .agents
                    .states
                    .keys()
                    .filter_map(|terminal| {
                        let facts = self.open_tabs.terminal_of(*terminal)?.title_facts();
                        let kind = self.agent_kind_in(&facts.programs)?;
                        let cwd = facts.cwd.filter(|_| kind.name == subagents::CLAUDE)?;
                        Some((*terminal, subagents::project_dir(&home, Path::new(&cwd))))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let (changed, next) = self.subagents.follow(agents, now);
        self.dirty |= changed;
        next
    }

    /// What the work of the agent in `terminal` left running in the
    /// background means, as its tooltip and screen readers say it: its
    /// `shells`, then its subagents, each counted and listed.
    pub(in crate::window) fn background_note(
        &self,
        terminal: BufferId,
        shells: &[String],
    ) -> String {
        let helpers = self.subagents.of(terminal);
        let mut parts = Vec::new();
        if !shells.is_empty() {
            parts.push(crate::window::strip::busy::background_note(shells));
        }
        if !helpers.is_empty() {
            let count = match helpers.len() {
                1 => "1 subagent".to_string(),
                n => format!("{n} subagents"),
            };
            let listed = format!("{count} running: {}", helpers.join(", "));
            parts.push(match shells.is_empty() {
                true => format!("Waiting, {listed}"),
                false => listed,
            });
        }
        parts.join("; ")
    }

    /// Terminals running an agent started by hand, with how each stands.
    /// Managed agents have their own rows, and stopped agents leave plain
    /// shells behind for the Terminals section.
    pub(in crate::window) fn detected_agents(&self) -> Vec<Detected> {
        let mut detected: Vec<Detected> = self
            .tabs
            .agents
            .states
            .keys()
            .filter_map(|terminal| {
                let term = self.open_tabs.terminal_of(*terminal)?;
                let managed = term
                    .mux_session()
                    .is_some_and(|session| record::branch_of_session(session).is_some());
                if managed {
                    return None;
                }
                let standing = self.terminal_standing(*terminal)?;
                let facts = term.title_facts();
                let shells = self
                    .busy
                    .background
                    .get(terminal)
                    .cloned()
                    .unwrap_or_default();
                let background = Background::of(standing, shells);
                let kind = self
                    .agent_kind_in(&facts.programs)
                    .map(|kind| kind.name.clone());
                let subagents = self.subagents_of(
                    kind.as_deref().unwrap_or_default(),
                    facts.cwd.as_deref().map(Path::new),
                );
                let folder = facts.cwd.map(|cwd| abbreviate_home(Path::new(&cwd)));
                let agent = kind.unwrap_or_else(|| self.buffer_full_name(*terminal));
                Some(Detected {
                    agent,
                    background,
                    subagents,
                    folder,
                    place: self.terminal_place(*terminal),
                    standing,
                    task: self.agent_task(*terminal),
                    terminal: *terminal,
                    unread: self.tabs.agents.unseen(*terminal),
                })
            })
            .collect();
        detected.sort_by_key(|detected| detected.terminal);
        detected
    }

    /// What `terminal`'s screen, new output on it, says of the agent in it:
    /// whether one runs (see [`Self::note_agent_presence`]), whether a
    /// permission it asked for was given, and where its hooks do not report,
    /// working while a line is led by a spinner, as an
    /// agent that sets no title (Antigravity) draws one, else as its title
    /// says.
    pub(in crate::window) fn note_agent_screen(&mut self, terminal: BufferId) {
        self.note_agent_presence(terminal);
        if self.tabs.agents.of(terminal) == Some(AgentState::Asking(AskKind::Permission)) {
            let spinning = self
                .open_tabs
                .terminal_of(terminal)
                .is_some_and(|term| screen_spinning(term.grid()));
            self.note_permission_screen(terminal, spinning);
        }
        if self.tabs.agents.reporting.contains(&terminal) || !self.runs_agent(terminal) {
            return;
        }
        let state = self.screen_state(terminal);
        self.set_agent_state(terminal, state);
    }

    /// What the screen of `terminal`, whose agent asks for permission, says
    /// of the prompt, a spinner on it when `spinning`. No hook tells that a
    /// permission was given: the next comes once the tool has finished, which
    /// can take minutes. The prompt takes the spinner's place, so a spinner
    /// back after it says the agent works again; one still there from before
    /// the prompt was drawn says nothing.
    fn note_permission_screen(&mut self, terminal: BufferId, spinning: bool) {
        match spinning {
            true if self.tabs.agents.prompted.contains(&terminal) => {
                self.set_agent_state(terminal, AgentState::Working);
            }
            true => {}
            false => {
                self.tabs.agents.prompted.insert(terminal);
            }
        }
    }

    /// The first of `programs`, a terminal's foreground program and what it
    /// started under it, nearest first, that is an agent `settings.darl`
    /// offers: the agent a `make dev` runs under `make` and `cargo`.
    pub(in crate::window) fn agent_kind_in(&self, programs: &[String]) -> Option<&AgentKind> {
        programs
            .iter()
            .find_map(|program| self.agent_kind_of_program(program))
    }

    /// Which of the agents `settings.darl` offers `program`, a terminal's
    /// foreground program by name, is: by its name, or its command's first
    /// word.
    pub(super) fn agent_kind_of_program(&self, program: &str) -> Option<&AgentKind> {
        self.config.agents.agents.iter().find(|kind| {
            kind.name == program || kind.command.split_whitespace().next() == Some(program)
        })
    }

    /// A bell or a desktop-notification sequence from `terminal`: an agent
    /// known to run there now waits for you, unless its hook said it asks
    /// you something, which says more. A terminal not known to run one is
    /// left alone, since any program rings the bell.
    pub(in crate::window) fn note_agent_attention(&mut self, terminal: BufferId) {
        if matches!(
            self.tabs.agents.of(terminal),
            Some(AgentState::Working | AgentState::Waiting)
        ) {
            self.set_agent_state(terminal, AgentState::Waiting);
        }
    }

    /// The agent in `terminal` now stands at `state`; the attention dot
    /// marks it when it starts waiting, or asking, where the user cannot see
    /// it.
    pub(in crate::window) fn set_agent_state(&mut self, terminal: BufferId, state: AgentState) {
        let before = self.tabs.agents.states.insert(terminal, state);
        if state == AgentState::Stopped {
            self.tabs.agents.reporting.remove(&terminal);
        }
        self.mark_agent_tab(terminal, state != AgentState::Stopped);
        if before == Some(state) {
            return;
        }
        self.tabs.agents.prompted.remove(&terminal);
        self.dirty = true;
        // In front of its pane, buried or zoomed out of sight being neither.
        let in_front = self
            .open_tabs
            .tab_of(terminal)
            .is_some_and(|tab| self.layout().main_shown_tabs().contains(&tab));
        let out_of_sight = !self.input.focus.window || !in_front;
        let needs_you = matches!(state, AgentState::Waiting | AgentState::Asking(_));
        match needs_you && out_of_sight {
            true => self.tabs.agents.unseen.insert(terminal),
            false => self.tabs.agents.unseen.remove(&terminal),
        };
        self.sync_live_views();
    }

    /// Take the attention dot off the waiting agents whose tabs are in
    /// front of their panes while the window has the focus: seen now.
    /// Called once a frame, before the strips take their marks.
    pub(in crate::window) fn mark_agents_seen(&mut self) {
        if !self.input.focus.window || self.tabs.agents.unseen.is_empty() {
            return;
        }
        let in_front: Vec<BufferId> = self
            .layout()
            .main_shown_tabs()
            .iter()
            .filter_map(|tab| self.open_tabs.buffer_of(tab))
            .collect();
        let before = self.tabs.agents.unseen.len();
        self.tabs
            .agents
            .unseen
            .retain(|terminal| !in_front.contains(terminal));
        // A card's dot goes with its tab's.
        if self.tabs.agents.unseen.len() != before {
            self.sync_live_views();
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `grid`'s screen has a line led by an active spinner: a braille
/// pattern first, past blanks, box-drawing, and nested-item prefixes (`↳`,
/// `•`, `·`), then a space and a word or step label (`⣽  Generating...`,
/// `── ⠋ Working ──`, `↳ ⠋ Subagent`, `│ ⠋ 1/3 Running`), or one of Claude
/// Code's star glyphs and a word ending in `…` (`✻ Thinking…`). Braille art,
/// static half-circle icons, and mid-sentence glyphs are not spinners.
fn screen_spinning(grid: &Grid) -> bool {
    (0..grid.rows()).any(|row| {
        let mut chars = (0..grid.cols())
            .filter_map(|col| grid.cell(row, col))
            .map(|cell| cell.ch)
            .skip_while(|ch| {
                *ch == ' ' || (BOX_FIRST..=BOX_LAST).contains(ch) || LINE_PREFIX.contains(ch)
            });
        let Some(glyph) = chars.next() else {
            return false;
        };
        if chars.next() != Some(' ') {
            return false;
        }
        let rest: String = chars.skip_while(|ch| *ch == ' ').collect();
        let word = rest.split(' ').next().unwrap_or_default();
        let braille = glyph != SPINNER_BLANK && (SPINNER_FIRST..=SPINNER_LAST).contains(&glyph);
        if braille {
            let starts_label = word
                .chars()
                .next()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '[');
            return starts_label && rest.chars().any(char::is_alphabetic);
        }
        STAR_SPINNER.contains(&glyph)
            && word.starts_with(char::is_alphabetic)
            && word.ends_with(WORKING_MARK)
    })
}

/// What an agent's terminal `title` says it is doing, past the glyph it
/// leads the title with to show how it stands (a spinner, `✳`).
fn task_of(title: &str) -> Option<String> {
    let title = title.trim();
    let mut chars = title.chars();
    let glyph = chars.next()?;
    let rest = chars.as_str();
    let task = match !glyph.is_ascii()
        && !glyph.is_alphanumeric()
        && (rest.is_empty() || rest.starts_with(' '))
    {
        true => rest.trim_start(),
        false => title,
    };
    (!task.is_empty()).then(|| task.to_string())
}

/// What an agent's terminal `title` says of it: working while a spinner
/// glyph (a braille pattern, as command-line spinners draw) leads it,
/// waiting otherwise.
fn title_state(title: &str) -> AgentState {
    let spinning = title
        .trim_start()
        .chars()
        .next()
        .is_some_and(|glyph| (SPINNER_FIRST..=SPINNER_LAST).contains(&glyph));
    match spinning {
        true => AgentState::Working,
        false => AgentState::Waiting,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::layout::NewTabPlace;

    use super::*;

    /// The focused tab's terminal, started idle where it has none.
    fn focused_terminal(app: &mut App) -> BufferId {
        let tab = app.layout().focused();
        crate::window::test_support::terminal_in(app, tab)
    }

    #[test]
    fn test_with_smart_new_tabs_a_terminal_running_an_agent_goes_to_the_front() {
        let mut app = crate::window::test_support::app_with_tabs(3);
        app.config.tabs.new_tab = NewTabPlace::Smart;
        let tab = TabId(2);
        app.layout_mut().focus(tab);
        let terminal = focused_terminal(&mut app);
        assert_eq!(app.layout().members().last(), Some(&tab), "last, at first");
        app.set_agent_state(terminal, AgentState::Working);
        assert_eq!(app.layout().members()[0], tab);
        app.layout_mut().add_tab(TabId(9));
        assert_eq!(
            app.layout().members()[1],
            TabId(9),
            "next to it, not before it"
        );
    }

    #[test]
    fn test_the_session_keeps_which_tabs_run_an_agent() {
        // Without it, an agent started before agent tabs went first stayed
        // among the others through every reload.
        let mut app = crate::window::test_support::app_with_tabs(3);
        app.layout_mut().focus(TabId(2));
        let terminal = focused_terminal(&mut app);
        app.set_agent_state(terminal, AgentState::Working);
        assert_eq!(app.capture_session().agents, [2]);
    }

    #[test]
    fn test_an_agent_running_through_a_reload_keeps_its_tab_s_place() {
        let mut app = crate::window::test_support::app_with_tabs(3);
        app.config.tabs.new_tab = NewTabPlace::Smart;
        let tab = TabId(2);
        app.layout_mut().focus(tab);
        let terminal = focused_terminal(&mut app);
        app.settle_restored_terminal(terminal);
        app.set_agent_state(terminal, AgentState::Working);
        assert_eq!(app.layout().members().last(), Some(&tab), "where it was");
        app.set_agent_state(terminal, AgentState::Stopped);
        app.set_agent_state(terminal, AgentState::Working);
        assert_eq!(
            app.layout().members()[0],
            tab,
            "an agent started again is new"
        );
    }

    #[test]
    fn test_a_report_reaches_the_terminal_its_shell_is_an_ancestor_of() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let Some(shell) = app.open_tabs.terminal(&tab).and_then(|t| t.child_pid()) else {
            return;
        };
        let report = |state| AgentReport {
            ancestors: vec![999_999, shell, 1],
            state,
        };
        let tab = app.open_tabs.buffer_of(&tab).expect("a terminal");
        app.take_agent_report(&report(AgentState::Working));
        assert_eq!(app.tabs.agents.of(tab), Some(AgentState::Working));
        app.take_agent_report(&AgentReport {
            ancestors: vec![999_999],
            state: AgentState::Stopped,
        });
        assert_eq!(
            app.tabs.agents.of(tab),
            Some(AgentState::Working),
            "no shell of ours"
        );
    }

    #[test]
    fn test_a_task_is_the_title_past_the_glyph_that_shows_how_it_stands() {
        assert_eq!(
            task_of("⠋ Refactoring the parser").as_deref(),
            Some("Refactoring the parser")
        );
        assert_eq!(task_of("✳ Claude Code").as_deref(), Some("Claude Code"));
        assert_eq!(task_of("vim main.rs").as_deref(), Some("vim main.rs"));
        assert_eq!(task_of("(1) build").as_deref(), Some("(1) build"));
        assert_eq!(task_of("✳ ").as_deref(), None);
    }

    #[test]
    fn test_a_line_led_by_a_spinner_and_a_word_says_the_screen_is_working() {
        let screen = |text: &str| {
            let mut grid = Grid::new(30, 3);
            for (row, line) in text.lines().enumerate() {
                grid.move_to(row, 0);
                line.chars().for_each(|ch| grid.print(ch));
            }
            screen_spinning(&grid)
        };
        assert!(screen("> Reply with just: hi\n⣽  Generating..."));
        assert!(!screen("> Reply with just: hi\n  hi"), "done");
        assert!(!screen("⣿⣿⣷⣄ ⣿⣿"), "braille art, no word");
        assert!(!screen("\u{2800} Blank"), "the blank pattern");
        assert!(screen("── ⠋ Working ──────"), "set in a border, as pi does");
        assert!(!screen("── ⠋ ──────"), "a border's spinner alone, no word");
        assert!(
            screen("> fix it\n✻ Thinking… (esc to interrupt)"),
            "Claude Code at work"
        );
        assert!(
            screen("✢ Germinating… (3s · esc to interrupt)"),
            "any of its frames"
        );
        for frame in STAR_SPINNER {
            let line = format!("{frame} Thinking… (esc to interrupt)");
            assert!(screen(&line), "every frame, so it never flickers: {frame}");
        }
        assert!(!screen("* a bullet"), "a bullet with no working word");
        assert!(!screen("> fix it\n✻ Worked for 12s"), "Claude Code done");
        assert!(
            !screen("· a list item"),
            "a star glyph with no working word"
        );
        assert!(
            screen("  ↳ ⠋ Subagent: searching"),
            "indented subagent spinner after prefix glyph"
        );
        assert!(
            screen("  │ ⠋ 1/3 Running tests"),
            "step spinner followed by count then words"
        );
        assert!(
            !screen("  ◐ Mode indicator"),
            "static half-circle UI icon is not a spinner"
        );
        assert!(
            !screen("prose mentioning ⠋ in the middle"),
            "mid-sentence braille glyph is not a spinner"
        );
    }

    #[test]
    fn test_a_spinner_leading_the_title_says_working_and_any_other_waiting() {
        assert_eq!(title_state("⠋ Refactoring the parser"), AgentState::Working);
        assert_eq!(title_state("  ⠹ claude"), AgentState::Working);
        assert_eq!(title_state("✳ Claude Code"), AgentState::Waiting);
        assert_eq!(title_state(""), AgentState::Waiting);
    }

    #[test]
    fn test_an_agent_is_known_by_its_name_or_its_command_s_program() {
        let app = App::new();
        let name = |program| {
            app.agent_kind_of_program(program)
                .map(|kind| kind.name.as_str())
        };
        assert_eq!(name("claude"), Some("claude"));
        assert_eq!(name("codex"), Some("codex"));
        assert_eq!(name("agy"), Some("antigravity"), "by its command's program");
        assert_eq!(name("kiro-cli"), Some("kiro"));
        assert_eq!(name("pi"), Some("pi"));
        assert_eq!(name("summer"), Some("summer"));
        assert_eq!(name("vim"), None);
    }

    #[test]
    fn test_an_agent_is_found_under_the_programs_it_runs_through() {
        let app = App::new();
        let found = |programs: &[&str]| {
            let programs: Vec<String> = programs.iter().map(|name| name.to_string()).collect();
            app.agent_kind_in(&programs).map(|kind| kind.name.clone())
        };
        let under_make = found(&["make", "cargo", "summer"]);
        assert_eq!(under_make.as_deref(), Some("summer"), "a `make dev`");
        assert_eq!(found(&["claude", "node"]).as_deref(), Some("claude"));
        assert_eq!(found(&["make", "cc"]), None, "a build runs no agent");
    }

    /// The same as [`typed_agent`], once the terminal's processes say it runs.
    fn sleeping_agent() -> Option<(App, BufferId)> {
        let (app, terminal) = typed_agent()?;
        assert!(
            wait_for_agent(&app, terminal, true),
            "the agent never started"
        );
        Some((app, terminal))
    }

    /// A terminal whose shell was typed `sleep`, counted as an agent, and the
    /// app it is open in: `None` where its processes cannot be read.
    fn typed_agent() -> Option<(App, BufferId)> {
        use winter_pty::CommandBuilder;
        use winter_terminal::session::Terminal;

        let (mut app, _) = crate::window::test_support::app_pane_and_id();
        app.config.agents.agents = vec![AgentKind {
            command: "sleep".to_string(),
            name: "sleep".to_string(),
            resume: None,
        }];
        let mut shell = CommandBuilder::new("bash");
        shell.args(["--norc", "--noprofile", "-i"]);
        let mut terminal =
            Terminal::with_command(40, 10, shell, 1000).expect("test terminal spawn");
        if !terminal.reads_processes() {
            return None;
        }
        terminal.write(b"sleep 30\n");
        let tab = app.alloc_tab_id();
        app.open_tabs.insert_terminal(tab, terminal);
        let buffer = app.open_tabs.buffer_of(&tab).expect("a terminal");
        Some((app, buffer))
    }

    /// Wait until `terminal`'s processes say an agent runs, or `running`
    /// false, none does: whether they did within a few seconds.
    fn wait_for_agent(app: &App, terminal: BufferId, running: bool) -> bool {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < deadline {
            let programs = app
                .open_tabs
                .terminal_of(terminal)
                .map(|term| term.title_facts().programs)
                .unwrap_or_default();
            if programs.contains(&"sleep".to_string()) == running {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn test_an_agent_that_prints_nothing_is_noticed_once_its_terminal_is_quiet() {
        // The shell echoes the command before the program starts, and what
        // was read then named the shell alone for as long as nothing else
        // was printed.
        let Some((mut app, terminal)) = typed_agent() else {
            return;
        };
        let due = |app: &App| {
            let terminal = app.open_tabs.terminal_of(terminal);
            terminal.expect("a terminal").facts_due()
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while !(app.runs_agent(terminal) && due(&app).is_none()) {
            assert!(Instant::now() < deadline, "noticed, and nothing more due");
            app.drain_all_panes();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn test_an_agent_seen_gone_stops_whatever_its_hooks_last_said() {
        // One that crashed sends no stop report: its processes say it.
        let Some((mut app, terminal)) = sleeping_agent() else {
            return;
        };
        app.note_agent_presence(terminal);
        assert!(app.runs_agent(terminal), "seen to start");
        app.take_hook_state(terminal, AgentState::Working);

        app.open_tabs
            .terminal_of_mut(terminal)
            .expect("a terminal")
            .write(b"\x03");
        assert!(
            wait_for_agent(&app, terminal, false),
            "the agent never ended"
        );
        app.note_agent_screen(terminal);

        assert_eq!(app.tabs.agents.of(terminal), Some(AgentState::Stopped));
        app.note_agent_attention(terminal);
        assert!(!app.runs_agent(terminal), "a bell in the shell wakes none");
        assert!(
            !app.tabs.agents.reporting.contains(&terminal),
            "its hooks speak for it no more"
        );
    }

    #[test]
    fn test_a_permission_given_is_known_by_the_spinner_coming_back() {
        // The shield stayed on the tab for as long as the allowed command
        // ran, asking for nothing.
        let mut app = App::new();
        let tab = focused_terminal(&mut app);
        let asking = AgentState::Asking(AskKind::Permission);
        for _ in 0..2 {
            app.take_hook_state(tab, asking);
            app.note_permission_screen(tab, true);
            assert_eq!(
                app.tabs.agents.of(tab),
                Some(asking),
                "the hook runs before the prompt is drawn over the spinner"
            );
            app.note_permission_screen(tab, false);
            assert_eq!(app.tabs.agents.of(tab), Some(asking), "the prompt is up");
            app.note_permission_screen(tab, true);
            assert_eq!(app.tabs.agents.of(tab), Some(AgentState::Working));
        }
    }

    #[test]
    fn test_a_title_never_overrules_an_agent_whose_hooks_report() {
        let mut app = App::new();
        let tab = focused_terminal(&mut app);
        app.take_hook_state(tab, AgentState::Waiting);
        app.note_agent_title(tab, "⠋ working away");
        assert_eq!(app.tabs.agents.of(tab), Some(AgentState::Waiting));
    }

    #[test]
    fn test_a_bell_means_waiting_only_where_an_agent_is_known_to_run() {
        let mut app = App::new();
        let tab = focused_terminal(&mut app);
        app.note_agent_attention(tab);
        assert_eq!(app.tabs.agents.of(tab), None, "any program rings the bell");
        app.set_agent_state(tab, AgentState::Working);
        app.note_agent_attention(tab);
        assert_eq!(app.tabs.agents.of(tab), Some(AgentState::Waiting));
    }

    #[test]
    fn test_the_attention_dot_lasts_from_waiting_out_of_sight_until_seen() {
        // An idle agent you have looked at is no news, however long it idles.
        let mut app = App::new();
        let tab = focused_terminal(&mut app);
        app.input.focus.window = true;
        app.set_agent_state(tab, AgentState::Waiting);
        assert!(!app.tabs.agents.unseen(tab), "waiting in sight");
        app.input.focus.window = false;
        app.set_agent_state(tab, AgentState::Working);
        app.set_agent_state(tab, AgentState::Waiting);
        app.mark_agents_seen();
        assert!(
            app.tabs.agents.unseen(tab),
            "the window is in the background"
        );
        app.input.focus.window = true;
        app.mark_agents_seen();
        assert!(!app.tabs.agents.unseen(tab), "seen now");
        app.input.focus.window = false;
        app.set_agent_state(tab, AgentState::Working);
        app.set_agent_state(tab, AgentState::Waiting);
        app.set_agent_state(tab, AgentState::Working);
        assert!(!app.tabs.agents.unseen(tab), "back at work");
    }

    #[test]
    fn test_a_card_wears_its_tab_s_dot_until_the_tab_is_seen() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let terminal = winter_terminal::session::Terminal::with_command(
            20,
            4,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("a terminal");
        app.open_tabs.insert_terminal(tab, terminal);
        let tab = app.open_tabs.buffer_of(&tab).expect("a terminal");
        app.input.focus.window = false;
        app.set_agent_state(tab, AgentState::Waiting);
        let unread = |app: &App| {
            app.detected_agents()
                .iter()
                .find(|detected| detected.terminal == tab)
                .map(|detected| detected.unread)
        };
        assert_eq!(unread(&app), Some(true), "waiting out of sight");
        app.input.focus.window = true;
        app.mark_agents_seen();
        assert_eq!(unread(&app), Some(false), "seen: cleared");
    }
}

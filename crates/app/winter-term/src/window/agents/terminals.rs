//! The terminals the Terminals view lists (see
//! `docs/design/agent-workspace.md`): every terminal open in the window, the
//! window's workspace's first, buried ones among them, then each workspace
//! put aside's, each by what it runs or last ran, so the view says what goes
//! on everywhere; one running an agent is marked as the agent stands. What
//! a terminal runs is read of its processes, which needs nothing of the
//! shell; the shell's own integration, where the user sources it, says
//! more: every command, and how each went. Showing one in a workspace put
//! aside goes to that workspace first.

use std::path::Path;

use winter_model::layout::{Layout, TabId};
use winter_model::path::abbreviate_home;
use winter_terminal::session::Terminal;

use super::super::App;
use super::super::editor::buffers::BufferId;
use super::super::notice::WindowNotice;
use super::super::panels::views::sessions::{BackgroundEntry, Ran, Standing, TerminalEntry};
use super::record;
use crate::control::AgentState;

// ========================================================================
// Constants
// ========================================================================

/// The shells the mux server runs a session's command line through, by
/// name.
const SHELLS: [&str; 6] = ["bash", "dash", "fish", "ksh", "sh", "zsh"];

// ========================================================================
// App: the terminals
// ========================================================================

impl App {
    /// Every terminal open in the window: the window's workspace's, shown
    /// or buried, then each workspace put aside's, by name, then each
    /// Floating Terminal started, shown or put away.
    pub(in crate::window) fn terminal_entries(&self) -> Vec<TerminalEntry> {
        let mut own: Vec<BufferId> = self
            .layout()
            .members()
            .iter()
            .filter_map(|tab| self.open_tabs.buffer_of(tab))
            .collect();
        own.extend(self.open_tabs.buried());
        let mut entries: Vec<TerminalEntry> = own
            .into_iter()
            .filter_map(|terminal| self.terminal_entry(terminal, None))
            .collect();
        let mut parked: Vec<(&String, &Layout)> = self.workspace.parked.iter().collect();
        parked.sort_by(|a, b| a.0.cmp(b.0));
        for (name, layout) in parked {
            entries.extend(
                layout
                    .members()
                    .iter()
                    .filter_map(|tab| self.open_tabs.buffer_of(tab))
                    .filter_map(|terminal| self.terminal_entry(terminal, Some(name))),
            );
        }
        let floating = self.parts.floating.iter().filter_map(|floating| {
            let terminal = self.open_tabs.buffer_of(&floating.tab)?;
            let mut entry = self.terminal_entry(terminal, None)?;
            entry.floating = true;
            Some(entry)
        });
        entries.extend(floating);
        entries
    }

    /// The mux server's sessions no terminal of the window is attached to,
    /// shown, buried, or in a workspace put aside, as the Sessions view's
    /// Background section lists them; an agent's are in its Agents section.
    pub(in crate::window) fn background_entries(&self) -> Vec<BackgroundEntry> {
        let attached: Vec<&str> = self
            .open_tabs
            .terminals()
            .filter_map(|(_, terminal)| terminal.mux_session())
            .collect();
        self.runtime
            .agents
            .sessions
            .iter()
            .filter(|info| !attached.contains(&info.name.as_str()))
            .filter(|info| record::branch_of_session(&info.name).is_none())
            .map(|info| BackgroundEntry {
                command: shown_command(&info.command).to_string(),
                name: info.name.clone(),
            })
            .collect()
    }

    /// Show `terminal`: where a tab shows it, as [`Self::reveal_tab`] does,
    /// or buried, in a tab of its own.
    pub(in crate::window) fn reveal_terminal(&mut self, terminal: BufferId) {
        match self.open_tabs.tab_of(terminal) {
            Some(tab) => self.reveal_tab(tab),
            None => self.show_buffer(terminal),
        }
    }

    /// Show `tab`, going first to the workspace put aside it is in; a
    /// Floating Terminal's shows over the window.
    pub(in crate::window) fn reveal_tab(&mut self, tab: TabId) {
        if self.show_floating_terminal_of(tab) {
            return;
        }
        let parked = self
            .workspace
            .parked
            .iter()
            .find(|(_, layout)| layout.contains(tab))
            .map(|(name, _)| name.clone());
        if let Some(name) = parked
            && let Err(why) = self.switch_workspace(&name)
        {
            self.notify(WindowNotice::AgentFailed(why));
            return;
        }
        self.show_tab(tab);
    }

    /// Whether `tab`'s agent shows that it waits for you, not seen yet: only
    /// while nothing it left runs, its shells' spinner saying more until
    /// they end.
    pub(in crate::window) fn tab_shows_unseen(&self, tab: TabId) -> bool {
        self.open_tabs
            .buffer_of(&tab)
            .is_some_and(|terminal| self.tabs.agents.unseen(terminal))
            && self.tab_standing(tab) != Some(Standing::Background)
    }

    /// Whether `tab` is a terminal waiting for a password while out of sight.
    pub(in crate::window) fn tab_waiting_for_password(&self, tab: TabId) -> bool {
        !self.is_shown(tab)
            && self
                .open_tabs
                .terminal(&tab)
                .is_some_and(Terminal::is_waiting_for_password)
    }

    /// `tab`, of the workspace put aside `workspace` names or the window's
    /// own, as the view lists it: `None` for no terminal, or one running an
    /// agent, which the Agents section lists.
    fn terminal_entry(&self, buffer: BufferId, workspace: Option<&str>) -> Option<TerminalEntry> {
        let terminal = self.open_tabs.terminal_of(buffer)?;
        if terminal
            .mux_session()
            .is_some_and(|session| record::branch_of_session(session).is_some())
            || self
                .tabs
                .agents
                .of(buffer)
                .is_some_and(|state| state != AgentState::Stopped)
        {
            return None;
        }
        let facts = terminal.title_facts();
        // The last command the shell reported (OSC 133), by its first line:
        // past the prompt waiting after it, which holds none yet.
        let last = terminal
            .scrollback()
            .blocks()
            .iter()
            .rev()
            .find_map(|block| {
                let command = block.command.lines().next()?.trim();
                (!command.is_empty()).then_some((command, block.exit_code))
            });
        let running = terminal.command_running() || facts.program.is_some();
        // Waiting at its prompt, it is named after its shell, as before it
        // ran anything; what it ran last goes under the name.
        let idle = || shell_name(terminal).unwrap_or_else(|| self.buffer_full_name(buffer));
        let (task, last, ran) = match (running, last) {
            // The processes say what runs exactly; the shell's own word, as
            // it echoed the line being edited, can hold its redraws.
            (true, last) => (
                terminal
                    .foreground_command_line()
                    .or_else(|| {
                        last.and_then(|(command, code)| code.is_none().then(|| command.to_string()))
                    })
                    .or_else(|| facts.program.clone())
                    .unwrap_or_else(|| self.buffer_full_name(buffer)),
                None,
                if terminal.is_waiting_for_password() {
                    Ran::Waiting
                } else {
                    Ran::Running
                },
            ),
            (false, Some((command, code))) => (
                idle(),
                Some(command.to_string()),
                match code {
                    Some(0) => Ran::Finished,
                    Some(code) => Ran::Failed(code),
                    None => Ran::Idle,
                },
            ),
            // What it last ran as its processes said, how it went unknown.
            (false, None) => (idle(), terminal.last_command(), Ran::Idle),
        };
        Some(TerminalEntry {
            floating: false,
            folder: facts.cwd.map(|cwd| abbreviate_home(Path::new(&cwd))),
            last,
            place: self.terminal_place(buffer),
            program: facts.program,
            ran,
            task,
            terminal: buffer,
            workspace: workspace.map(str::to_string),
        })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a session runs, as the server lists it, without the shell the
/// server runs a command line through: `npm run dev` of
/// `/usr/bin/zsh -c npm run dev`.
fn shown_command(command: &str) -> &str {
    let is_shell = |program: &str| {
        let name = Path::new(program)
            .file_name()
            .and_then(|name| name.to_str());
        name.is_some_and(|name| SHELLS.contains(&name))
    };
    command
        .split_once(" -c ")
        .filter(|(program, _)| is_shell(program))
        .map_or(command, |(_, line)| line)
}

/// The name of the shell `terminal` started, `zsh` of `/usr/bin/zsh -l`:
/// what a terminal that has run nothing is called. A mux terminal's shell
/// is the server's to say, so it has none here.
fn shell_name(terminal: &Terminal) -> Option<String> {
    if terminal.mux_session().is_some() {
        return None;
    }
    let program = terminal.shell_command().split_whitespace().next()?;
    let name = Path::new(program).file_name()?;
    Some(name.to_string_lossy().into_owned())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use winter_mux::protocol::SessionInfo;

    use super::*;
    use crate::window::test_support::{app_pane_and_id, idle_terminal};

    fn session(name: &str) -> SessionInfo {
        SessionInfo {
            attach_count: 0,
            cols: 80,
            command: "/usr/bin/zsh -c make watch".to_string(),
            created: 0,
            name: name.to_string(),
            rows: 24,
        }
    }

    #[test]
    fn test_a_floating_terminal_is_listed_as_one_and_opening_it_shows_it() {
        let (mut app, pane) = app_pane_and_id();
        let (a, b) = (PathBuf::from("/projects/a"), PathBuf::from("/projects/b"));
        app.show_floating_for(Some(a), idle_terminal());
        let tab = app.floating_terminal_shown().expect("shown");
        app.show_floating_for(Some(b), idle_terminal());
        app.hide_floating_terminal();
        let floating = app.open_tabs.buffer_of(&tab).expect("a terminal");
        let pane_terminal = app.open_tabs.buffer_of(&pane).expect("a terminal");

        let entries = app.terminal_entries();
        let listed = entries.iter().find(|entry| entry.terminal == floating);
        assert!(listed.is_some_and(|entry| entry.floating), "{entries:?}");
        assert!(
            entries
                .iter()
                .any(|entry| entry.terminal == pane_terminal && !entry.floating),
            "the pane's terminal is an ordinary one"
        );

        app.reveal_tab(tab);
        assert_eq!(app.floating_terminal_shown(), Some(tab), "over the window");
        assert!(!app.layout().contains(tab), "still in no pane");
    }

    #[test]
    fn test_the_background_lists_sessions_no_tab_shows_and_leaves_agents_to_their_section() {
        let mut app = App::new();
        app.runtime
            .agents
            .set_sessions(vec![session("build"), session("agent-claude-1")]);
        let entries = app.background_entries();
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.name.as_str(), entry.command.as_str()))
                .collect::<Vec<_>>(),
            [("build", "make watch")],
            "an agent's session is in the Agents section"
        );
    }

    #[test]
    fn test_a_terminal_back_at_its_prompt_is_named_after_its_shell_with_its_last_command_under() {
        let mut app = App::new();
        let tab = app.layout().focused();
        let mut terminal = Terminal::with_command(
            20,
            4,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("test pane spawn");
        // Shell integration's marks of `cargo test` failing, then the next
        // prompt waiting.
        terminal.feed_program_output(
            b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\cargo test\x1b]133;C\x1b\\\r\n\
              \x1b]133;D;1\x1b\\\x1b]133;A\x1b\\$ ",
        );
        app.open_tabs.insert_terminal(tab, terminal);
        let buffer = app.open_tabs.buffer_of(&tab).expect("a terminal");
        let entry = app
            .terminal_entries()
            .into_iter()
            .find(|entry| entry.terminal == buffer)
            .expect("listed");
        assert_eq!(entry.task, "cat", "named after its shell, not the command");
        assert_eq!(entry.last.as_deref(), Some("cargo test"));
        assert_eq!(entry.ran, Ran::Failed(1));
    }

    #[test]
    fn test_a_session_s_command_is_shown_without_the_shell_it_runs_through() {
        assert_eq!(shown_command("/usr/bin/zsh -c npm run dev"), "npm run dev");
        assert_eq!(shown_command("(default shell)"), "(default shell)");
        assert_eq!(
            shown_command("vim -c q notes"),
            "vim -c q notes",
            "not a shell's -c"
        );
    }
}

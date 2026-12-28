//! `Session: Switch to`: every agent, terminal, background mux session, and
//! tmux session as one picker, a section for each kind.

use misty::picker::{MatchOn, MultiSource, Resume, Row, RowKey};
use winter_base::project;
use winter_model::paint::IconKind;
use winter_model::path::expand_home;

use super::model::{BackgroundEntry, Ran, Standing, TerminalEntry, agent_icon_kind, by_place};
use super::overview::{
    BACKGROUND_SYMBOL, FILTER_BACKGROUND, FILTER_FLOATING, FILTER_TERMINAL, FILTER_TMUX,
    Overviewed, SECTION_AGENTS, SECTION_BACKGROUND, SECTION_FLOATING, SECTION_TERMINALS,
    SECTION_TMUX, TMUX_SYMBOL, terminal_symbol,
};
use super::tmux::{Hosts, TmuxEntry};
use super::{AgentRow, Done, ROW_ACTIONS, ensure_mux_server};
use crate::icons;
use crate::window::App;
use crate::window::notice::WindowNotice;
use crate::window::picker::sources::{BURIED_HINT, Entry, IconRow, Listing, pane_hint};
use crate::window::picker::{AgentRequest, Preview, WindowOutcome};

// ========================================================================
// Constants
// ========================================================================

/// The picker's id, title, and what its empty query line says.
const SWITCH_PICKER: &str = "switch_to_session";
const SWITCH_TITLE: &str = "Sessions: Enter shows or attaches";
const SWITCH_PLACEHOLDER: &str = "Agent, terminal, project, command, or folder";

// ========================================================================
// App: the session switcher
// ========================================================================

impl App {
    /// `Session: Switch to`: look for the agents and sessions there are, then
    /// list them.
    pub(in crate::window) fn open_session_switcher(&mut self) {
        let dir = self.working_dir();
        self.on_agent_thread(move |inbox| {
            ensure_mux_server(inbox)?;
            Ok(Done::Switching(Overviewed::look(&dir)))
        });
    }

    /// Open the picker of what was `found` and of the open terminals. A host
    /// not asked yet for its tmux sessions is asked now, for the next time.
    pub(super) fn show_session_switcher(&mut self, found: Overviewed) {
        self.keep_sessions(found.sessions, found.tmux);
        self.ask_hosts_for_tmux(Hosts::Unanswered);
        let agents = self.agent_rows(found.agents).into_iter().map(agent_entry);
        let mut open = self.terminal_entries();
        open.sort_by_key(|entry| by_place(entry.place));
        let (floating, terminals): (Vec<_>, Vec<_>) =
            open.into_iter().partition(|entry| entry.floating);
        let background = self.background_entries().into_iter().map(background_entry);
        let tmux = self.tmux_sessions().into_iter().map(tmux_entry);
        let sections = [
            (
                SECTION_AGENTS,
                listing_of(agents).extra_actions(&ROW_ACTIONS),
            ),
            (
                SECTION_TERMINALS,
                listing_of(terminals.into_iter().map(terminal_entry)),
            ),
            (
                SECTION_FLOATING,
                listing_of(floating.into_iter().map(terminal_entry)),
            ),
            (SECTION_BACKGROUND, listing_of(background)),
            (SECTION_TMUX, listing_of(tmux)),
        ];
        if sections.iter().all(|(_, listing)| listing.is_empty()) {
            self.notify(WindowNotice::NoAgents);
            return;
        }
        let mut source = MultiSource::<WindowOutcome, Preview>::new(SWITCH_PICKER, SWITCH_TITLE)
            .placeholder(SWITCH_PLACEHOLDER)
            .match_on(MatchOn::LABEL | MatchOn::COLUMNS | MatchOn::KEYWORDS)
            .resume(Resume::Never);
        for (heading, listing) in sections {
            source.push_section(heading, Box::new(listing));
        }
        self.open_picker(Box::new(source));
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A section's listing of `entries`.
fn listing_of(entries: impl Iterator<Item = Entry>) -> Listing {
    let mut listing = Listing::new(SWITCH_PICKER, SWITCH_TITLE);
    for entry in entries {
        listing.push(entry);
    }
    listing
}

/// An agent's row, as the agents' own picker has it.
pub(super) fn agent_entry(agent: AgentRow) -> Entry {
    let row = Row::new(RowKey(0), agent.name.as_str())
        .with_icon_kind(agent_icon_kind(&agent.kind))
        .with_busy(agent.standing == Standing::Working)
        .with_columns(agent.columns);
    Entry::new(row, agent.open).with_actions(agent.actions)
}

/// An open terminal's row: what it runs, its project, its last command, and
/// its folder, with where it is at the right.
fn terminal_entry(entry: TerminalEntry) -> Entry {
    let folder = entry.folder.unwrap_or_default();
    let project = project::repository_name(&expand_home(&folder)).unwrap_or_default();
    let hint = match (entry.workspace, entry.place) {
        (Some(workspace), _) => workspace,
        (None, Some(place)) => pane_hint(place.pane - 1),
        (None, None) if entry.floating => String::new(),
        (None, None) => BURIED_HINT.to_string(),
    };
    let symbol = terminal_symbol(entry.floating);
    let icon = match entry.program.filter(|name| icons::has_program_icon(name)) {
        Some(name) => IconKind::Program { name },
        None => IconKind::Symbol { name: symbol },
    };
    let kind = match entry.floating {
        true => FILTER_FLOATING,
        false => FILTER_TERMINAL,
    };
    let row = Row::new(RowKey(0), entry.task)
        .with_icon_kind(icon)
        .with_busy(entry.ran == Ran::Running)
        .with_columns([project, entry.last.unwrap_or_default(), folder])
        .with_hint(hint)
        .with_keywords([kind]);
    let show = AgentRequest::ShowTerminal(entry.terminal);
    Entry::new(row, WindowOutcome::Agent(show))
}

/// The row of a mux session no tab shows: its name and what it runs.
fn background_entry(entry: BackgroundEntry) -> Entry {
    let row = Row::new(RowKey(0), entry.name.as_str())
        .with_icon_kind(IconKind::Symbol {
            name: BACKGROUND_SYMBOL,
        })
        .with_columns([String::new(), entry.command])
        .with_keywords([FILTER_BACKGROUND]);
    let attach = AgentRequest::AttachSession(entry.name);
    Entry::new(row, WindowOutcome::Agent(attach))
}

/// A tmux session's row: its name, its host, and what it holds.
fn tmux_entry(entry: TmuxEntry) -> Entry {
    let host = entry.target.server.host().unwrap_or_default().to_string();
    let row = Row::new(RowKey(0), entry.target.name.as_str())
        .with_icon_kind(IconKind::Symbol { name: TMUX_SYMBOL })
        .with_columns([host, entry.holds()])
        .with_keywords([FILTER_TMUX]);
    let attach = AgentRequest::AttachTmux(entry.target);
    Entry::new(row, WindowOutcome::Agent(attach))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::picker::{Feed, Source};
    use winter_base::remote::TmuxServer;
    use winter_mux::protocol::SessionInfo;

    use super::*;
    use crate::window::agents::model::TabPlace;
    use crate::window::agents::tmux::TmuxTarget;
    use crate::window::editor::buffers::BufferId;
    use crate::window::picker::sources::listing::CHOOSE;
    use crate::window::test_support::app_pane_and_id;

    /// The mux session and the tmux session a look found.
    fn found() -> Overviewed {
        Overviewed {
            agents: Vec::new(),
            sessions: vec![SessionInfo {
                attach_count: 0,
                cols: 80,
                command: "npm run dev".to_string(),
                created: 0,
                name: "dev-server".to_string(),
                rows: 24,
            }],
            tmux: vec![TmuxEntry {
                clients: 0,
                target: TmuxTarget {
                    id: "$0".to_string(),
                    name: "notes".to_string(),
                    server: TmuxServer::Local,
                },
                windows: 2,
            }],
        }
    }

    /// An open terminal in no pane, a Floating Terminal's when `floating`.
    fn terminal(floating: bool) -> TerminalEntry {
        TerminalEntry {
            floating,
            folder: None,
            last: None,
            place: None,
            program: None,
            ran: Ran::Idle,
            terminal: BufferId(7),
            task: "zsh".to_string(),
            workspace: None,
        }
    }

    /// What `Enter` on the row of `entry` does.
    fn chosen(entry: Entry) -> Option<WindowOutcome> {
        listing_of(std::iter::once(entry)).run(CHOOSE.id, RowKey(0), "")
    }

    /// The hint at the right of the row of `entry`.
    fn hint(entry: Entry) -> String {
        match listing_of(std::iter::once(entry)).feed("") {
            Feed::Fixed(rows) => rows[0].hint.clone(),
            _ => panic!("a listing's rows are fixed"),
        }
    }

    #[test]
    fn test_every_kind_of_session_is_listed_under_its_heading() {
        let (mut app, _) = app_pane_and_id();
        app.show_session_switcher(found());
        app.settle_picker();
        let picker = app.parts.picker().expect("open");
        assert_eq!(picker.id(), SWITCH_PICKER);
        let rows = picker.view().rows;
        let sections: Vec<&str> = rows
            .iter()
            .filter_map(|shown| shown.row.section.as_deref())
            .collect();
        assert_eq!(
            sections,
            [SECTION_TERMINALS, SECTION_BACKGROUND, SECTION_TMUX]
        );
        assert_eq!(rows[1].row.label, "dev-server");
        assert_eq!(rows[2].row.label, "notes");
    }

    #[test]
    fn test_enter_shows_an_open_terminal_and_attaches_the_rest() {
        let mut found = found();
        let tmux = found.tmux.remove(0);
        let target = tmux.target.clone();
        let background = BackgroundEntry {
            command: "npm run dev".to_string(),
            name: "dev-server".to_string(),
        };
        let does = |request| Some(WindowOutcome::Agent(request));
        assert_eq!(
            chosen(terminal_entry(terminal(false))),
            does(AgentRequest::ShowTerminal(BufferId(7)))
        );
        assert_eq!(
            chosen(background_entry(background)),
            does(AgentRequest::AttachSession("dev-server".to_string()))
        );
        assert_eq!(
            chosen(tmux_entry(tmux)),
            does(AgentRequest::AttachTmux(target))
        );
    }

    #[test]
    fn test_a_terminal_says_where_it_is() {
        let shown = TerminalEntry {
            place: Some(TabPlace { pane: 2, tab: 1 }),
            ..terminal(false)
        };
        let parked = TerminalEntry {
            workspace: Some("winter".to_string()),
            ..shown.clone()
        };
        assert_eq!(hint(terminal_entry(shown)), "pane 2");
        assert_eq!(hint(terminal_entry(parked)), "winter");
        assert_eq!(hint(terminal_entry(terminal(false))), BURIED_HINT);
        assert_eq!(
            hint(terminal_entry(terminal(true))),
            "",
            "its heading says so"
        );
    }
}

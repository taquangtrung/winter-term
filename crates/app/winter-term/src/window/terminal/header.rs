//! A terminal's header: its folder as a path, each folder a press away in
//! Dir, and its git branch, shown where `terminal { show-header }` says: by
//! default while a full-screen program or an agent hides the prompt that says
//! where the terminal is.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use winter_model::editor::{Header, HeaderPart, HeaderSegment, PathPart};
use winter_model::layout::TabId;
use winter_model::paint::IconKind;
use winter_model::path::{path_part_label, path_parts};
use winter_model::view::ToolbarTone;
use winter_terminal::session::Host;

use crate::config::TerminalHeader;
use crate::control::AgentState;
use crate::window::App;
use crate::window::status::{BRANCH_SYMBOL, PLACE_FOR, discover_project_and_branch};

// ========================================================================
// Data Structures
// ========================================================================

/// Each terminal's git branch as its header last read it off the disk: read
/// again when its folder changes, or once [`PLACE_FOR`] has passed, and only
/// while the header is drawn.
#[derive(Default)]
pub(in crate::window) struct HeaderBranches(RefCell<HashMap<TabId, ReadBranch>>);

/// A folder's branch as read, and when.
struct ReadBranch {
    branch: Option<String>,
    cwd: PathBuf,
    read_at: Instant,
}

// ========================================================================
// HeaderBranches Implementations
// ========================================================================

impl HeaderBranches {
    /// The git branch of `cwd` for terminal `tab`, read again only once it
    /// is stale.
    fn branch(&self, tab: TabId, cwd: &Path, now: Instant) -> Option<String> {
        let mut read = self.0.borrow_mut();
        let fresh = read
            .get(&tab)
            .filter(|read| read.cwd == cwd && now < read.read_at + PLACE_FOR);
        if let Some(read) = fresh {
            return read.branch.clone();
        }
        let (_, branch) = discover_project_and_branch(cwd);
        read.insert(
            tab,
            ReadBranch {
                branch: branch.clone(),
                cwd: cwd.to_path_buf(),
                read_at: now,
            },
        );
        branch
    }
}

// ========================================================================
// App
// ========================================================================

impl App {
    /// Whether terminal `tab` shows its header, as `terminal { show-header }`
    /// says: an agent counts while it works or waits, and a full-screen
    /// program while it holds the alternate screen. A terminal that has not
    /// said where it is shows none.
    pub(in crate::window) fn shows_terminal_header(&self, tab: TabId) -> bool {
        let Some(terminal) = self.open_tabs.terminal(&tab) else {
            return false;
        };
        let agent = || {
            let state = self
                .open_tabs
                .buffer_of(&tab)
                .and_then(|terminal| self.tabs.agents.of(terminal));
            matches!(
                state,
                Some(AgentState::Asking(_) | AgentState::Working | AgentState::Waiting)
            )
        };
        let shown = match self.config.terminal_header {
            TerminalHeader::Never => false,
            TerminalHeader::Always => true,
            TerminalHeader::AgentsOnly => agent(),
            TerminalHeader::FullScreenAndAgents => terminal.grid().is_alt_screen() || agent(),
        };
        shown && terminal.title_facts().cwd.is_some()
    }

    /// The header terminal `tab` shows, if it shows one: its folder as a
    /// path and its git branch.
    pub(in crate::window) fn terminal_header(&self, tab: TabId) -> Option<Header> {
        if !self.shows_terminal_header(tab) {
            return None;
        }
        let terminal = self.open_tabs.terminal(&tab)?;
        let facts = terminal.title_facts();
        let cwd = PathBuf::from(facts.cwd.as_deref()?);
        let path = path_parts(&cwd)
            .iter()
            .map(|part| PathPart::new(path_part_label(part)))
            .collect();
        let mut summary = Vec::new();
        // A folder on another machine has no branch this one can read.
        let local = matches!(facts.host, Host::Local);
        let branch = local
            .then(|| self.parts.header_branches.branch(tab, &cwd, Instant::now()))
            .flatten();
        if let Some(branch) = branch {
            summary.push(HeaderPart::label(branch, ToolbarTone::Normal).with_icon(
                IconKind::Symbol {
                    name: BRANCH_SYMBOL,
                },
            ));
        }
        Some(Header::new(vec![
            HeaderSegment::Path(path),
            HeaderSegment::Summary(summary),
        ]))
    }

    /// Resize the panes when a shown terminal's header came or went since
    /// the last frame (a full-screen program started, an agent ended), so
    /// its grid gives up or takes back the header's room. Called once a
    /// frame; it reads only what the terminals already hold.
    pub(in crate::window) fn follow_terminal_headers(&mut self) {
        let headers: Vec<TabId> = self
            .layout()
            .main_shown_tabs()
            .into_iter()
            .filter(|tab| self.shows_terminal_header(*tab))
            .collect();
        if headers != self.runtime.seen_headers {
            self.runtime.seen_headers = headers;
            self.resize_all_panes();
            self.dirty = true;
        }
    }

    /// The folder part `at` of terminal `tab`'s header path names, to list
    /// in Dir; `None` for a folder on another machine, which Dir cannot
    /// list from here.
    pub(in crate::window) fn terminal_header_folder(
        &self,
        tab: TabId,
        at: usize,
    ) -> Option<PathBuf> {
        let facts = self.open_tabs.terminal(&tab)?.title_facts();
        if !matches!(facts.host, Host::Local) {
            return None;
        }
        path_parts(Path::new(&facts.cwd?)).get(at).cloned()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use winter_terminal::session::Terminal;

    /// What a full-screen program writes on starting: the alternate screen.
    const ENTER_FULL_SCREEN: &[u8] = b"\x1b[?1049h";

    /// A window whose focused tab is a terminal in `/src/app`, and that tab.
    fn terminal_app() -> (App, TabId) {
        let mut app = App::new();
        let tab = app.layout().focused();
        let mut terminal = Terminal::with_command(
            40,
            8,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("a terminal");
        terminal.feed_program_output(b"\x1b]7;file://localhost/src/app\x1b\\");
        app.open_tabs.insert_terminal(tab, terminal);
        (app, tab)
    }

    #[test]
    fn test_by_default_a_header_shows_for_a_full_screen_program_or_an_agent() {
        let (mut app, tab) = terminal_app();
        let terminal = app.open_tabs.buffer_of(&tab).expect("a terminal");
        assert!(
            !app.shows_terminal_header(tab),
            "a shell's prompt says where it is"
        );
        app.set_agent_state(terminal, AgentState::Working);
        assert!(app.shows_terminal_header(tab), "an agent at work");
        app.set_agent_state(terminal, AgentState::Stopped);
        assert!(!app.shows_terminal_header(tab), "an agent gone");
        app.open_tabs
            .terminal_mut(&tab)
            .expect("the terminal")
            .feed_program_output(ENTER_FULL_SCREEN);
        assert!(app.shows_terminal_header(tab), "a full-screen program");
    }

    #[test]
    fn test_each_choice_shows_the_header_where_it_says() {
        let (mut app, tab) = terminal_app();
        let terminal = app.open_tabs.buffer_of(&tab).expect("a terminal");
        app.open_tabs
            .terminal_mut(&tab)
            .expect("the terminal")
            .feed_program_output(ENTER_FULL_SCREEN);
        app.config.terminal_header = TerminalHeader::AgentsOnly;
        assert!(!app.shows_terminal_header(tab), "no agent runs");
        app.set_agent_state(terminal, AgentState::Waiting);
        assert!(app.shows_terminal_header(tab), "an agent waiting");
        app.config.terminal_header = TerminalHeader::Never;
        assert!(!app.shows_terminal_header(tab));
        app.config.terminal_header = TerminalHeader::Always;
        app.set_agent_state(terminal, AgentState::Stopped);
        assert!(app.shows_terminal_header(tab), "a plain shell too");
    }

    #[test]
    fn test_the_header_names_the_folder_and_takes_a_band_of_the_pane() {
        let (mut app, tab) = terminal_app();
        app.config.terminal_header = TerminalHeader::Always;
        let header = app.terminal_header(tab).expect("a header");
        let path: Vec<&str> = header
            .path()
            .iter()
            .map(|part| part.name.as_str())
            .collect();
        assert_eq!(path.last(), Some(&"app"), "{path:?}");
        assert_eq!(
            app.terminal_header_folder(tab, path.len() - 1),
            Some(PathBuf::from("/src/app")),
            "its last part is the folder itself"
        );
        let bounds = app.pane_bounds()[0].1;
        let bands = app.pane_bands(tab, bounds);
        let band = bands.header.expect("a band for it");
        assert!(
            bands.content.y >= band.y + band.height,
            "the grid starts under it"
        );
        app.config.terminal_header = TerminalHeader::Never;
        assert_eq!(app.pane_bands(tab, bounds).header, None);
    }
}

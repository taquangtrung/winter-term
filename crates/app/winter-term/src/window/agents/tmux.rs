//! The tmux sessions `Sessions: Gallery` offers: this machine's, and those
//! of every host a terminal of the window is logged in to over SSH. A host
//! is asked only as the gallery opens, each on a thread of its own, its
//! sessions joining the gallery as it answers.

use std::io;

use winter_base::remote::{RemoteError, SshLogin, TmuxServer, TmuxSession};
use winter_emulator::MAX_SCROLLBACK;
use winter_pty::CommandBuilder;
use winter_terminal::session::Terminal;

use super::Done;
use crate::window::App;
use crate::window::editor::buffers::{BufferId, Owner};
use crate::window::notice::{Failure, WindowNotice};

// ========================================================================
// Constants
// ========================================================================

/// The variable tmux sets inside its panes: Winter started from one would
/// hand it on, and tmux refuses to attach where it is set.
const TMUX_ENV: &str = "TMUX";

// ========================================================================
// Data Structures
// ========================================================================

/// A tmux session to attach to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct TmuxTarget {
    /// What its server calls it.
    pub(in crate::window) id: String,
    /// Its name, as it was when listed.
    pub(in crate::window) name: String,
    /// Where it runs.
    pub(in crate::window) server: TmuxServer,
}

/// What a host said of its tmux sessions.
pub(in crate::window) struct TmuxAnswer {
    /// The terminal logged in there.
    pub(in crate::window) from: BufferId,
    /// The host asked, by name.
    pub(in crate::window) host: String,
    /// Its sessions, or why it did not say.
    pub(in crate::window) said: Result<Vec<TmuxEntry>, String>,
}

/// A tmux session as the gallery lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct TmuxEntry {
    /// How many clients are attached to it.
    pub(in crate::window) clients: usize,
    /// What opening it attaches to.
    pub(in crate::window) target: TmuxTarget,
    /// How many windows it has.
    pub(in crate::window) windows: usize,
}

// ========================================================================
// TmuxTarget
// ========================================================================

impl TmuxTarget {
    /// What its tab is called: its name, and its host's when elsewhere.
    fn label(&self) -> String {
        match self.server.host() {
            Some(host) => format!("{} ({host})", self.name),
            None => self.name.clone(),
        }
    }
}

// ========================================================================
// App: tmux sessions
// ========================================================================

impl App {
    /// Ask every host a terminal is logged in to for its tmux sessions, for
    /// the open gallery.
    pub(super) fn ask_hosts_for_tmux(&self) {
        for (from, login) in self.ssh_logins() {
            self.on_agent_thread(move |_| {
                let host = login.host.clone();
                let said = tmux_entries(TmuxServer::Ssh(login))
                    .map_err(|error| io::Error::from(error).to_string());
                Ok(Done::Tmux(TmuxAnswer { from, host, said }))
            });
        }
    }

    /// Every way the window's terminals are logged in to a host, once each,
    /// with the first terminal that is, in the order they were opened.
    fn ssh_logins(&self) -> Vec<(BufferId, SshLogin)> {
        let mut found: Vec<(BufferId, SshLogin)> = self
            .open_tabs
            .terminals()
            .filter_map(|(terminal, held)| Some((terminal, held.ssh_login()?)))
            .collect();
        found.sort_by_key(|(terminal, _)| terminal.0);
        let mut logins: Vec<(BufferId, SshLogin)> = Vec::new();
        for (terminal, login) in found {
            if !logins.iter().any(|(_, known)| known.is_same_login(&login)) {
                logins.push((terminal, login));
            }
        }
        logins
    }

    /// Open a tab attached to the tmux session `target`, named after it.
    pub(super) fn attach_tmux(&mut self, target: TmuxTarget) {
        let argv = target.server.attach_command(&target.id);
        let Some((program, args)) = argv.split_first() else {
            return;
        };
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.env_remove(TMUX_ENV);
        if let TmuxServer::Ssh(SshLogin { dir: Some(dir), .. }) = &target.server {
            command.cwd(dir);
        }
        let (cols, rows) = self.focused_grid_size();
        let scrollback = self.config.scrollback_lines.unwrap_or(MAX_SCROLLBACK);
        let id = self.alloc_tab_id();
        match Terminal::with_command(cols.max(1), rows.max(1), command, scrollback) {
            Ok(mut terminal) => {
                // Why it could not attach stays to be read.
                terminal.keep_on_failure();
                self.push_new_tab(id, terminal);
                if let Some(buffer) = self.open_tabs.buffer_of(&id) {
                    self.tabs
                        .set_name(Owner::Buffer(buffer), Some(target.label()));
                    self.runtime.agents.tmux_tabs.insert(buffer, target);
                }
                self.sync_live_views();
            }
            Err(error) => self.notify(WindowNotice::AttachFailed(Failure {
                error: error.to_string(),
                what: target.label(),
            })),
        }
    }

    /// The name of the tmux session `terminal` was opened to attach to.
    pub(in crate::window) fn tmux_label(&self, terminal: BufferId) -> Option<String> {
        let target = self.runtime.agents.tmux_tabs.get(&terminal)?;
        Some(target.label())
    }

    /// Whether a terminal of the window was opened to attach to `target`
    /// and is still there: it stands for the session in the gallery.
    pub(super) fn has_tmux_tab(&self, target: &TmuxTarget) -> bool {
        self.runtime
            .agents
            .tmux_tabs
            .iter()
            .any(|(terminal, held)| {
                held.id == target.id
                    && is_same_server(&held.server, &target.server)
                    && self.open_tabs.terminal_of(*terminal).is_some()
            })
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The tmux sessions of `server`, as the gallery lists them.
pub(super) fn tmux_entries(server: TmuxServer) -> Result<Vec<TmuxEntry>, RemoteError> {
    let entry = |session: TmuxSession| TmuxEntry {
        clients: session.clients,
        target: TmuxTarget {
            id: session.id,
            name: session.name,
            server: server.clone(),
        },
        windows: session.windows,
    };
    Ok(server.sessions()?.into_iter().map(entry).collect())
}

/// Whether `one` and `other` are the same server, reached the same way.
fn is_same_server(one: &TmuxServer, other: &TmuxServer) -> bool {
    match (one, other) {
        (TmuxServer::Local, TmuxServer::Local) => true,
        (TmuxServer::Ssh(one), TmuxServer::Ssh(other)) => one.is_same_login(other),
        (TmuxServer::Local, TmuxServer::Ssh(_)) | (TmuxServer::Ssh(_), TmuxServer::Local) => false,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::editor::closing::Closing;

    fn target(id: &str, server: TmuxServer) -> TmuxTarget {
        TmuxTarget {
            id: id.to_string(),
            name: "work".to_string(),
            server,
        }
    }

    #[test]
    fn test_a_tab_opened_for_a_session_stands_for_it_and_closes_without_asking() {
        let mut app = App::new();
        // No such session: what the tab shows is not what is tested.
        let local = target("$999999", TmuxServer::Local);
        app.attach_tmux(local.clone());
        let tab = app.layout().focused();
        let buffer = app.open_tabs.buffer_of(&tab).expect("a terminal");
        assert_eq!(app.tmux_label(buffer).as_deref(), Some("work"));
        assert!(app.has_tmux_tab(&local));
        let login = SshLogin {
            destination: "box".to_string(),
            dir: None,
            host: "box".to_string(),
            options: Vec::new(),
        };
        assert!(
            !app.has_tmux_tab(&target("$999999", TmuxServer::Ssh(login))),
            "another server's session has the same id"
        );
        // Full screen, as tmux is, which counts as a program running.
        let terminal = app.open_tabs.terminal_mut(&tab).expect("a terminal");
        terminal.feed_program_output(b"\x1b[?1049h");
        assert!(terminal.has_foreground_process());
        assert!(!app.ask_before_closing_tab(tab), "nothing is lost");
        app.close_tab_now(tab, Closing::Keep);
        assert!(!app.has_tmux_tab(&local), "listed again");
    }
}

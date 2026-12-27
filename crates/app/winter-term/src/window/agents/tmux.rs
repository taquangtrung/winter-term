//! The tmux sessions the gallery and the Sessions views offer: this
//! machine's, and those of every host a terminal of the window is logged in
//! to over SSH. Asking a host logs in to it once more, so it is asked only as
//! one of them is shown or told to read again, on a thread of its own.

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
    /// How the host was reached.
    pub(in crate::window) login: SshLogin,
    /// Its sessions, or why it did not say.
    pub(in crate::window) said: Result<Vec<TmuxEntry>, String>,
}

/// Which hosts to ask for their tmux sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum Hosts {
    /// Every one: the user asked.
    All,
    /// Those that have not said yet.
    Unanswered,
}

/// The tmux sessions found so far.
#[derive(Default)]
pub(in crate::window) struct TmuxFound {
    /// The hosts asked, in the order they first were.
    hosts: Vec<AskedHost>,
    /// This machine's.
    pub(super) local: Vec<TmuxEntry>,
}

/// A host asked for its tmux sessions.
struct AskedHost {
    /// Whether it has yet to answer.
    asking: bool,
    login: SshLogin,
    /// What it last said; `None` before it has, or when it could not.
    sessions: Option<Vec<TmuxEntry>>,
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
// TmuxEntry
// ========================================================================

impl TmuxEntry {
    /// What it holds: `2 windows, 1 attached`.
    pub(in crate::window) fn holds(&self) -> String {
        let windows = match self.windows {
            1 => "1 window".to_string(),
            count => format!("{count} windows"),
        };
        match self.clients {
            0 => windows,
            clients => format!("{windows}, {clients} attached"),
        }
    }
}

// ========================================================================
// TmuxFound
// ========================================================================

impl TmuxFound {
    /// Which of `logins` to ask now, `hosts` saying of which, noted as asked:
    /// never one that has yet to answer. A host no longer logged in to is
    /// forgotten.
    fn start_asking(
        &mut self,
        logins: Vec<(BufferId, SshLogin)>,
        hosts: Hosts,
    ) -> Vec<(BufferId, SshLogin)> {
        self.hosts
            .retain(|host| host.asking || is_among(&logins, &host.login));
        logins
            .into_iter()
            .filter(|(_, login)| {
                let known = self.hosts.iter_mut().find(|h| h.login.is_same_login(login));
                let Some(host) = known else {
                    self.hosts.push(AskedHost {
                        asking: true,
                        login: login.clone(),
                        sessions: None,
                    });
                    return true;
                };
                let asks = !host.asking && (hosts == Hosts::All || host.sessions.is_none());
                host.asking |= asks;
                asks
            })
            .collect()
    }

    /// Keep what a host said.
    fn keep(&mut self, answer: &TmuxAnswer) {
        let sessions = answer.said.as_ref().ok().cloned();
        let known = self
            .hosts
            .iter_mut()
            .find(|host| host.login.is_same_login(&answer.login));
        match known {
            Some(host) => {
                host.asking = false;
                host.sessions = sessions;
            }
            None => self.hosts.push(AskedHost {
                asking: false,
                login: answer.login.clone(),
                sessions,
            }),
        }
    }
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
    /// Ask the hosts terminals are logged in to for their tmux sessions,
    /// `hosts` saying which.
    pub(in crate::window) fn ask_hosts_for_tmux(&mut self, hosts: Hosts) {
        let logins = self.ssh_logins();
        for (from, login) in self.runtime.agents.tmux.start_asking(logins, hosts) {
            self.on_agent_thread(move |_| {
                let said = tmux_entries(TmuxServer::Ssh(login.clone()))
                    .map_err(|error| io::Error::from(error).to_string());
                Ok(Done::Tmux(TmuxAnswer { from, login, said }))
            });
        }
    }

    /// Show what a host said of its tmux sessions, in whichever of the
    /// gallery and the Sessions views is up.
    pub(super) fn take_tmux_answer(&mut self, answer: TmuxAnswer) {
        self.runtime.agents.tmux.keep(&answer);
        self.add_tmux_tiles(answer);
        self.sync_live_views();
    }

    /// The tmux sessions found, as the Sessions views list them: this
    /// machine's, then those of each host still logged in to, but for one a
    /// tab was opened for.
    pub(in crate::window) fn tmux_sessions(&self) -> Vec<TmuxEntry> {
        let found = &self.runtime.agents.tmux;
        let logins = match found.hosts.is_empty() {
            true => Vec::new(),
            false => self.ssh_logins(),
        };
        let remote = found
            .hosts
            .iter()
            .filter(|host| is_among(&logins, &host.login))
            .filter_map(|host| host.sessions.as_ref())
            .flatten();
        found
            .local
            .iter()
            .chain(remote)
            .filter(|entry| !self.has_tmux_tab(&entry.target))
            .cloned()
            .collect()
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
            if !is_among(&logins, &login) {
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

/// Whether `logins` hold one that reaches its host as `login` does.
fn is_among(logins: &[(BufferId, SshLogin)], login: &SshLogin) -> bool {
    logins.iter().any(|(_, other)| other.is_same_login(login))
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

    fn login(destination: &str) -> SshLogin {
        SshLogin {
            destination: destination.to_string(),
            dir: None,
            host: destination.to_string(),
            options: Vec::new(),
        }
    }

    fn answer(login: &SshLogin, said: Result<&str, &str>) -> TmuxAnswer {
        TmuxAnswer {
            from: BufferId(1),
            login: login.clone(),
            said: said.map_err(str::to_string).map(|id| {
                vec![TmuxEntry {
                    clients: 0,
                    target: target(id, TmuxServer::Ssh(login.clone())),
                    windows: 1,
                }]
            }),
        }
    }

    #[test]
    fn test_a_host_is_asked_again_only_once_it_failed_or_the_user_says() {
        let mut found = TmuxFound::default();
        let logins = || vec![(BufferId(1), login("box")), (BufferId(2), login("den"))];
        let ask = |found: &mut TmuxFound, hosts| -> Vec<String> {
            let asked = found.start_asking(logins(), hosts);
            asked.into_iter().map(|(_, login)| login.host).collect()
        };
        assert_eq!(ask(&mut found, Hosts::Unanswered), ["box", "den"]);
        assert!(ask(&mut found, Hosts::All).is_empty(), "both still asked");
        found.keep(&answer(&login("box"), Ok("$1")));
        found.keep(&answer(&login("den"), Err("needs a password")));
        assert_eq!(ask(&mut found, Hosts::Unanswered), ["den"]);
        found.keep(&answer(&login("den"), Ok("$1")));
        assert!(ask(&mut found, Hosts::Unanswered).is_empty(), "both said");
        assert_eq!(ask(&mut found, Hosts::All), ["box", "den"]);
    }

    // Only Linux says how a terminal is logged in.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_a_host_s_sessions_are_listed_while_a_terminal_is_logged_in_there() {
        use std::time::{Duration, Instant};
        let mut app = App::new();
        // A program called `ssh` whose one argument reads as its host.
        let mut command = CommandBuilder::new("bash");
        command.args(["-c", "exec -a ssh sleep 60"]);
        let terminal = Terminal::with_command(20, 4, command, MAX_SCROLLBACK).expect("spawned");
        let tab = app.layout().focused();
        app.open_tabs.insert_terminal(tab, terminal);
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.ssh_logins().is_empty() {
            assert!(Instant::now() < deadline, "never logged in");
            std::thread::sleep(Duration::from_millis(20));
        }
        app.take_tmux_answer(answer(&login("60"), Ok("$1")));
        app.take_tmux_answer(answer(&login("elsewhere"), Ok("$2")));
        let ids = |app: &App| -> Vec<String> {
            let listed = app.tmux_sessions().into_iter();
            listed.map(|entry| entry.target.id).collect()
        };
        assert_eq!(ids(&app), ["$1"], "no terminal is logged in elsewhere");
        let terminal = app.open_tabs.terminal_mut(&tab).expect("a terminal");
        terminal.write(b"\x03");
        while !ids(&app).is_empty() {
            assert!(Instant::now() < deadline, "listed though logged out");
            std::thread::sleep(Duration::from_millis(20));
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
        assert!(
            !app.has_tmux_tab(&target("$999999", TmuxServer::Ssh(login("box")))),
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

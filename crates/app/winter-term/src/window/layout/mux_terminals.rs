//! Terminals run as sessions of the mux server (`mux-terminals`), so what
//! runs in them keeps running when the window closes: each is a session of
//! its own, named for the setting, started with the environment a terminal
//! of the window's own gets, and ended when its tab closes for good.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use winter_mux::client::MuxClient;
use winter_mux::protocol::Spawn;
use winter_mux::server::default_socket_path;
use winter_terminal::session::{Reach, Terminal, program_env};

use crate::window::App;
use crate::window::notice::WindowNotice;

// ========================================================================
// Constants
// ========================================================================

/// What the name of a session a terminal runs in starts with, telling it
/// apart from an agent's and from one made with `winter mux new`.
const SESSION_PREFIX: &str = "term-";

/// How long the server has to confirm a new session.
const SPAWN_WAIT: Duration = Duration::from_millis(500);

/// Numbers the sessions this window starts, after its process id, so two
/// windows never name one alike.
static SESSIONS_STARTED: AtomicU32 = AtomicU32::new(0);

// ========================================================================
// App: mux terminals
// ========================================================================

impl App {
    /// A terminal running `shell` (the server's default shell when `None`)
    /// in `cwd`, as a new session of the mux server, which is started when
    /// none runs. `None`, said why, when no session could be made: the
    /// caller opens a terminal of the window's own instead.
    pub(in crate::window) fn spawn_mux_terminal(
        &mut self,
        cols: usize,
        rows: usize,
        shell: Option<&str>,
        scrollback: usize,
        cwd: Option<&str>,
    ) -> Option<Terminal> {
        if !self.mux_server_ready() {
            return None;
        }
        let path = default_socket_path();
        let session = format!(
            "{SESSION_PREFIX}{}-{}",
            std::process::id(),
            SESSIONS_STARTED.fetch_add(1, Ordering::Relaxed)
        );
        let spawn = Spawn {
            cols: u16::try_from(cols).unwrap_or(u16::MAX),
            command: shell.map(str::to_string),
            cwd: cwd.map(str::to_string),
            env: program_env(Reach::AnyWindow),
            rows: u16::try_from(rows).unwrap_or(u16::MAX),
            session: session.clone(),
        };
        let started = MuxClient::connect(&path)
            .map_err(|error| error.to_string())
            .and_then(|mut client| client.spawn_confirmed(spawn, SPAWN_WAIT));
        if let Err(why) = started {
            self.notify(WindowNotice::MuxTerminalLocal(why));
            return None;
        }
        match Terminal::new_mux_at(&path, cols, rows, &session, scrollback) {
            Ok(terminal) => Some(terminal),
            Err(error) => {
                end_session(&path, &session);
                self.notify(WindowNotice::MuxTerminalLocal(error.to_string()));
                None
            }
        }
    }

    /// The window is quitting: unless the next start restores its tabs,
    /// end the sessions `mux-terminals` started whose shell waits at its
    /// prompt, as nothing would come back to them and nothing runs in them.
    /// Those with a program running keep running, for `winter mux list`
    /// or the Agents sidebar's Terminals to show.
    pub(in crate::window) fn leave_terminal_sessions(&self) {
        if self.config.restore_session {
            return;
        }
        let path = default_socket_path();
        for (_, terminal) in self.open_tabs.terminals() {
            if let Some(session) = terminal.mux_session()
                && is_terminal_session(session)
                && !terminal.has_foreground_process()
            {
                end_session(&path, session);
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// End the session `terminal` runs in, when `mux-terminals` started it: it
/// is let go of for good, and its session would otherwise run on with
/// nothing to show it. An agent's session, and one made by hand, are left
/// running.
pub(in crate::window) fn end_terminal_session(terminal: &Terminal) {
    let Some(session) = terminal
        .mux_session()
        .filter(|session| is_terminal_session(session))
    else {
        return;
    };
    end_session(&default_socket_path(), session);
}

/// Whether `session` is one `mux-terminals` started for a terminal, which
/// ends when its tab closes for good, unlike an agent's or one made by hand.
pub(in crate::window) fn is_terminal_session(session: &str) -> bool {
    session.starts_with(SESSION_PREFIX)
}

/// The session `terminal` shows, where the user or an agent named it: one
/// `mux-terminals` started goes by what runs in it, as any terminal does.
pub(in crate::window) fn named_session(terminal: &Terminal) -> Option<&str> {
    terminal
        .mux_session()
        .filter(|session| !is_terminal_session(session))
}

/// Ask the server at `path` to end `session`; nothing when it cannot be
/// reached, as then nothing runs there to end.
fn end_session(path: &str, session: &str) {
    if let Ok(mut client) = MuxClient::connect(path) {
        let _ = client.kill(session);
    }
}

//! The tmux sessions on this machine or on a host a terminal is logged in to
//! over SSH: listing them, and the command that attaches to one.

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use crate::process::command;

use super::RemoteError;
use super::run::{self, QUICK, SHELL, SHELL_SCRIPT, SSH};

// ========================================================================
// Constants
// ========================================================================

/// How long this machine's tmux may take: it answers at once, or is stuck.
const LOCAL: Duration = Duration::from_secs(2);

/// The variable tmux sets inside its panes, which keeps it from attaching.
const TMUX_ENV: &str = "TMUX";

/// Every session, as `ID:WINDOWS:CLIENTS:NAME` lines; none without a tmux
/// or a server. A name cannot hold a `:`. The `PATH` takes in where macOS
/// packages go, which a shell that is no login shell leaves out.
const LIST: &str = concat!(
    "PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin\"; ",
    "command -v tmux >/dev/null 2>&1 || exit 0; ",
    "tmux -u list-sessions -F ",
    "\"#{session_id}:#{session_windows}:#{session_attached}:#{session_name}\" 2>/dev/null; ",
    "exit 0"
);

/// Attaches to the session whose id is `$1`.
const ATTACH: &str = concat!(
    "PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin\"; ",
    "exec tmux attach-session -t \"$1\""
);

/// What a session's id starts with, digits following.
const ID_PREFIX: char = '$';

/// How many fields a line of [`LIST`] has.
const FIELDS: usize = 4;

// ========================================================================
// Data Structures
// ========================================================================

/// Where a tmux server runs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TmuxServer {
    /// On this machine.
    Local,
    /// On a host over SSH.
    Ssh(SshLogin),
}

/// How a running `ssh` reached its host, to reach it the same way again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SshLogin {
    /// The destination as `ssh` was given it: `me@box`.
    pub destination: String,
    /// Where `ssh` was started, which a key's relative path is read from.
    pub dir: Option<PathBuf>,
    /// The host alone, as it is shown: `box`.
    pub host: String,
    /// The options that say how to connect, each before its value.
    pub options: Vec<String>,
}

/// A tmux session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TmuxSession {
    /// How many clients are attached to it.
    pub clients: usize,
    /// What tmux calls it for as long as its server runs: `$3`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// How many windows it has.
    pub windows: usize,
}

// ========================================================================
// TmuxServer
// ========================================================================

impl TmuxServer {
    /// Its sessions: none where there is no tmux, or no server running.
    pub fn sessions(&self) -> Result<Vec<TmuxSession>, RemoteError> {
        let output = match self {
            // There is no tmux on Windows, nor a shell to ask for it.
            TmuxServer::Local if cfg!(windows) => return Ok(Vec::new()),
            TmuxServer::Local => {
                let mut command: Command = command(SHELL);
                command.args([SHELL_SCRIPT, LIST]).env_remove(TMUX_ENV);
                run::output(&mut command, LOCAL)?
            }
            TmuxServer::Ssh(login) => run::login_script(login, LIST, QUICK)?,
        };
        Ok(parse_sessions(&String::from_utf8_lossy(&output)))
    }

    /// The command line that attaches a terminal to the session `id`, the
    /// program first.
    pub fn attach_command(&self, id: &str) -> Vec<String> {
        match self {
            TmuxServer::Local => [SHELL, SHELL_SCRIPT, ATTACH, SHELL, id]
                .map(str::to_string)
                .to_vec(),
            TmuxServer::Ssh(login) => {
                let mut argv = vec![SSH.to_string()];
                argv.extend(run::login_args(login));
                argv.extend(["-t", "--", &login.destination].map(str::to_string));
                argv.push(run::shell_line(ATTACH, &[id]));
                argv
            }
        }
    }

    /// The host it is on, or `None` for this machine.
    pub fn host(&self) -> Option<&str> {
        match self {
            TmuxServer::Local => None,
            TmuxServer::Ssh(login) => Some(&login.host),
        }
    }
}

// ========================================================================
// SshLogin
// ========================================================================

impl SshLogin {
    /// Whether `other` reaches the same host in the same way, wherever each
    /// was started.
    pub fn is_same_login(&self, other: &SshLogin) -> bool {
        self.destination == other.destination && self.options == other.options
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The sessions a [`LIST`] printed, any line that is not one left out.
fn parse_sessions(output: &str) -> Vec<TmuxSession> {
    output.lines().filter_map(parse_session).collect()
}

/// The session one line of a [`LIST`] tells of.
fn parse_session(line: &str) -> Option<TmuxSession> {
    let mut fields = line.splitn(FIELDS, ':');
    let id = fields.next()?;
    let digits = id.strip_prefix(ID_PREFIX)?;
    if digits.is_empty() || !digits.chars().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    Some(TmuxSession {
        id: id.to_string(),
        windows: fields.next()?.parse().ok()?,
        clients: fields.next()?.parse().ok()?,
        name: fields.next()?.to_string(),
    })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sessions_are_read_past_lines_that_are_none() {
        let found = parse_sessions("$0:3:1:work\nno server\n$x:1:0:bad\n$12:1:0:thử x\n");
        let seen: Vec<_> = found
            .iter()
            .map(|s| (s.id.as_str(), s.windows, s.clients, s.name.as_str()))
            .collect();
        assert_eq!(seen, [("$0", 3, 1, "work"), ("$12", 1, 0, "thử x")]);
    }

    #[test]
    fn test_attaching_over_ssh_keeps_the_login_and_the_id_from_the_far_shell() {
        let server = TmuxServer::Ssh(SshLogin {
            destination: "me@box".to_string(),
            dir: None,
            host: "box".to_string(),
            options: vec!["-p".to_string(), "2222".to_string()],
        });
        let argv = server.attach_command("$3");
        let at = argv.iter().position(|arg| arg == "--").expect("a --");
        assert!(argv[..at].windows(2).any(|pair| pair == ["-p", "2222"]));
        assert!(
            argv[..at].contains(&"-t".to_string()),
            "a terminal for tmux"
        );
        assert_eq!(argv[at + 1], "me@box");
        assert!(
            argv[at + 2].ends_with(" sh '$3'"),
            "quoted, or the far shell would expand it: {}",
            argv[at + 2]
        );
    }

    /// End to end against a real host running a tmux session:
    /// `WINTER_TEST_SSH=<host> cargo test -- --ignored test_a_host_lists`.
    #[test]
    #[ignore = "needs a host with a tmux session named in WINTER_TEST_SSH"]
    fn test_a_host_lists_its_tmux_sessions() {
        let host = std::env::var("WINTER_TEST_SSH").expect("a host");
        let server = TmuxServer::Ssh(SshLogin {
            destination: host.clone(),
            dir: None,
            host,
            options: Vec::new(),
        });
        let found = server.sessions().expect("the host answers");
        assert!(!found.is_empty(), "no session there");
        println!("{found:?}\n{:?}", server.attach_command(&found[0].id));
    }
}

//! Control channel: tiny IPC sockets the windowed app listens on so an
//! external `winter --reload` invocation can ask a running instance to save
//! its session, relaunch itself, and exit, and a `winter --edit-wait` in one
//! of its panes can have it edit a file. Every window listens on a socket of
//! its own, which the `GIT_EDITOR` of its panes names, so a commit started in
//! one window is edited in that window; the first window launched also owns
//! the shared socket `--reload` targets, and a `winter workspace` in one of
//! its panes reaches the window that pane is in the same way. Reuses the mux subsystem's
//! length-prefixed JSON framing ([`winter_mux::protocol`]) rather than
//! inventing a second wire format, but is otherwise unrelated to mux: this
//! socket carries one-shot control requests, not multiplexed PTY sessions.
//!
//! One request is answered on the listener's own thread rather than the
//! window's: `winter profile` asking how the window is ([`ControlMessage::Diagnose`]),
//! which a frozen window must still answer.

use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

use serde::{Deserialize, Serialize};

use winter_base::edit_wait::ANSWER_ACCEPTED;
use winter_base::paths::{CONTROL_SOCKET_ENV, control_socket_path, own_control_socket_path};
use winter_mux::protocol::{decode, encode};

use crate::diagnose::Diagnosis;

// ========================================================================
// Constants
// ========================================================================

/// How long the listener waits for a connected peer to send its message and
/// close, before giving up. Without it, a connection that never closes
/// wedges `read_to_end` forever, dropping every later `--reload` request.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// The largest control request read, in bytes: a request names a file at
/// most, so anything longer is not one.
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// How long the listener waits after a failed `accept` before trying again.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// How long `winter profile` waits for a window's account of itself: `gdb`
/// walking every stack takes up to a minute.
const DIAGNOSE_TIMEOUT: Duration = Duration::from_secs(90);

// ========================================================================
// Data Structures
// ========================================================================

/// A message sent over the control channel.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) enum ControlMessage {
    /// An agent in one of the window's terminals says how it stands. The
    /// sender is `winter agent report`, run by the agent's own hook.
    AgentReport(AgentReport),
    /// Answer with the window's account of itself ([`Diagnosis`]), from the
    /// listener's thread. The sender is `winter profile`.
    Diagnose,
    /// Open this file in the app's own editor and answer once it is closed.
    /// The sender is `winter --edit-wait`, standing in for `$EDITOR` under a
    /// program (`git commit`) that blocks until the editor exits.
    Edit {
        /// The file to edit.
        path: PathBuf,
    },
    /// Save the session, relaunch a fresh instance, and exit.
    Reload,
    /// Act on the window's workspaces and answer how it went. The sender is
    /// `winter workspace`, usually run in one of the window's own panes.
    Workspace(WorkspaceCommand),
}

/// How an agent stands, as its hook reports it: the mux server's own word
/// for it, since a managed agent reports there.
pub use winter_mux::protocol::{AgentState, AskKind};

/// What `winter agent report` tells a window.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct AgentReport {
    /// The process ids from the reporter's parent upward: one of them is the
    /// shell of the terminal the agent runs in, which is how the window
    /// knows which, without a variable that a reload would lose.
    pub ancestors: Vec<u32>,
    /// How the agent stands.
    pub state: AgentState,
}

/// What `winter workspace` asks a window to do with its workspaces.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum WorkspaceCommand {
    /// Make the project `dir` is in a workspace, called `name` or by its
    /// folder's name, and put the window in it.
    Add {
        /// A directory of the project.
        dir: PathBuf,
        /// What to call it; `None` for its folder's name.
        name: Option<String>,
    },
    /// Add the project `dir` is in to the window's workspace.
    AddFolder {
        /// A directory of the project.
        dir: PathBuf,
    },
    /// Every workspace, the window's own marked.
    List,
    /// Forget a workspace, leaving its folders as they are.
    Remove {
        /// The workspace to forget.
        name: String,
    },
    /// Call the window's workspace something else.
    Rename {
        /// What to call it.
        name: String,
    },
    /// Switch the window to a workspace.
    Switch {
        /// The workspace to switch to.
        name: String,
    },
}

/// A window's answer to a [`WorkspaceCommand`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct WorkspaceAnswer {
    /// Whether the command went through.
    pub ok: bool,
    /// What it did, or why it did not.
    pub text: String,
}

/// What [`spawn_listener`] started: the requests the control sockets deliver,
/// and this window's own socket file.
#[derive(Debug)]
pub(crate) struct ControlListener {
    /// `None` when no socket could be bound, so no request ever arrives.
    pub(crate) requests: Option<mpsc::Receiver<ControlRequest>>,
    /// `None` when this window's own socket could not be bound.
    pub(crate) socket: Option<SocketFile>,
}

/// A [`ControlMessage`] with the connection it arrived on, kept open so a
/// message that waits for an answer can give one.
#[derive(Debug)]
pub(crate) struct ControlRequest {
    pub(crate) message: ControlMessage,
    pub(crate) stream: UnixStream,
}

/// A socket file this window bound, removed when the window closes so
/// closed windows leave none behind.
#[derive(Debug)]
pub(crate) struct SocketFile {
    path: String,
}

// ========================================================================
// Socket path
// ========================================================================

/// The socket a command run in a shell reaches a window through: the one
/// [`CONTROL_SOCKET_ENV`] names in a window's own panes, else the shared one
/// ([`control_socket_path`]).
pub fn reachable_socket_path() -> String {
    std::env::var(CONTROL_SOCKET_ENV)
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(control_socket_path)
}

// ========================================================================
// Listener (GUI-side)
// ========================================================================

/// Start listening on this window's own control socket, and on the shared
/// one unless another instance already owns it, each in a background thread
/// feeding one receiver a poller can drain. Only the first-launched instance
/// owns the shared socket, so a `--reload` request always targets that one.
pub(crate) fn spawn_listener() -> ControlListener {
    let own_path = own_control_socket_path();
    let own = bind_fresh(&own_path);
    let socket = own.is_some().then_some(SocketFile { path: own_path });
    let (tx, rx) = mpsc::channel();
    let mut listening = false;
    for listener in [bind_fresh(&control_socket_path()), own]
        .into_iter()
        .flatten()
    {
        spawn_accept_loop(listener, tx.clone());
        listening = true;
    }
    ControlListener {
        requests: listening.then_some(rx),
        socket,
    }
}

/// Accept connections on `listener` in a background thread, sending each
/// request read to `tx` until the receiver is gone.
fn spawn_accept_loop(listener: UnixListener, tx: mpsc::Sender<ControlRequest>) {
    thread::spawn(move || {
        loop {
            let Ok((stream, _)) = listener.accept() else {
                // Out of file descriptors, most likely: retrying at once would
                // spin a core until one frees up.
                thread::sleep(ACCEPT_RETRY_DELAY);
                continue;
            };
            let Some(request) = read_request(stream) else {
                continue;
            };
            // Answered here, never by the window, which may be frozen; on a
            // thread of its own, since `gdb` takes a while.
            if matches!(request.message, ControlMessage::Diagnose) {
                thread::spawn(move || answer_diagnosis(request.stream));
                continue;
            }
            if tx.send(request).is_err() {
                break;
            }
            winter_base::wake::wake_window();
        }
    });
}

/// Bind the socket, clearing a stale file left by a crashed instance but
/// leaving a live listener alone: if connecting to the existing path
/// succeeds, another instance already owns it.
fn bind_fresh(path: &str) -> Option<UnixListener> {
    let listener = match UnixListener::bind(path) {
        Ok(listener) => listener,
        Err(_) if UnixStream::connect(path).is_ok() => return None,
        Err(_) => {
            let _ = std::fs::remove_file(path);
            UnixListener::bind(path).ok()?
        }
    };
    // This user's alone: whoever can connect can ask this window to reload or
    // to open files.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).ok()?;
    }
    Some(listener)
}

fn read_request(stream: UnixStream) -> Option<ControlRequest> {
    read_request_with_timeout(stream, READ_TIMEOUT)
}

fn read_request_with_timeout(mut stream: UnixStream, timeout: Duration) -> Option<ControlRequest> {
    stream.set_read_timeout(Some(timeout)).ok()?;
    let mut buf = Vec::new();
    // A request is a path at most; a sender writing more is not one.
    (&mut stream)
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_REQUEST_BYTES {
        return None;
    }
    let message = decode(&buf)?;
    // The deadline was for the request; the answer is written, never read.
    stream.set_read_timeout(None).ok()?;
    Some(ControlRequest { message, stream })
}

// ========================================================================
// Client (CLI-side)
// ========================================================================

/// Connect to a running instance's control socket and ask it to reload.
pub fn request_reload(path: &str) -> anyhow::Result<()> {
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(&encode(&ControlMessage::Reload))?;
    Ok(())
}

/// Tell the window at `path` how an agent in one of its terminals stands;
/// nothing comes back.
pub fn report_agent(path: &str, report: AgentReport) -> anyhow::Result<()> {
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(&encode(&ControlMessage::AgentReport(report)))?;
    Ok(())
}

/// Ask a running instance to edit `file` and wait until its editing editor
/// closes. Whether the edit was kept comes back; an error means no instance
/// could be reached or it went away without answering.
///
/// A relative `file` is resolved here, against this process's directory:
/// the instance runs somewhere else, and `git` names its message file
/// relative to the repository it runs in (`.git/COMMIT_EDITMSG`).
pub fn request_edit(path: &str, file: PathBuf) -> anyhow::Result<bool> {
    let file = std::path::absolute(&file)?;
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(&encode(&ControlMessage::Edit { path: file }))?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    anyhow::ensure!(!answer.is_empty(), "the app closed without answering");
    Ok(answer == [ANSWER_ACCEPTED])
}

/// Ask a running instance to carry out `command` on its workspaces, and
/// return its answer. An error means no instance could be reached or it went
/// away without answering.
///
/// A relative directory in `command` is resolved here, against this process's
/// directory, since the instance runs somewhere else.
pub fn request_workspace(path: &str, command: WorkspaceCommand) -> anyhow::Result<WorkspaceAnswer> {
    let command = match command {
        WorkspaceCommand::Add { dir, name } => WorkspaceCommand::Add {
            dir: std::path::absolute(dir)?,
            name,
        },
        WorkspaceCommand::AddFolder { dir } => WorkspaceCommand::AddFolder {
            dir: std::path::absolute(dir)?,
        },
        other => other,
    };
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(&encode(&ControlMessage::Workspace(command)))?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    decode(&answer).ok_or_else(|| anyhow::anyhow!("the app closed without answering"))
}

/// Ask a running instance for its account of itself. An error means no
/// instance could be reached, or it did not answer in time.
pub fn request_diagnosis(path: &str) -> anyhow::Result<Diagnosis> {
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(&encode(&ControlMessage::Diagnose))?;
    stream.shutdown(std::net::Shutdown::Write)?;
    stream.set_read_timeout(Some(DIAGNOSE_TIMEOUT))?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    decode(&answer).ok_or_else(|| anyhow::anyhow!("the app closed without answering"))
}

/// Answer a [`ControlMessage::Diagnose`] on the connection it came on.
fn answer_diagnosis(mut stream: UnixStream) {
    let _ = stream.write_all(&encode(&crate::diagnose::take()));
}

/// Answer a [`ControlMessage::Workspace`] on the connection it came on.
pub(crate) fn answer_workspace(mut stream: UnixStream, answer: &WorkspaceAnswer) {
    let _ = stream.write_all(&encode(answer));
}

// ========================================================================
// SocketFile
// ========================================================================

impl Drop for SocketFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_base::edit_wait::EditWaiter;

    use super::*;

    #[test]
    fn test_control_message_round_trips_through_mux_framing() {
        let encoded = encode(&ControlMessage::Reload);
        let decoded: ControlMessage = decode(&encoded).expect("decode");
        assert!(matches!(decoded, ControlMessage::Reload));
    }

    #[test]
    fn test_bind_fresh_skips_a_socket_a_live_listener_already_owns() {
        let path = std::env::temp_dir()
            .join(format!(
                "winter-control-test-{}-{:?}.sock",
                std::process::id(),
                thread::current().id()
            ))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);

        let first = bind_fresh(&path).expect("first bind should succeed");
        assert!(
            bind_fresh(&path).is_none(),
            "a live listener must not be displaced"
        );

        drop(first);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_read_message_gives_up_on_a_stalled_connection_instead_of_hanging_forever() {
        // Regression: `read_to_end` had no timeout, so a connection that
        // never closes (a hung or misbehaving client) wedged the listener
        // thread forever, silently dropping every later `--reload` request.
        let path = std::env::temp_dir()
            .join(format!(
                "winter-control-stall-test-{}-{:?}.sock",
                std::process::id(),
                thread::current().id()
            ))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind");

        // Held open and never written to or closed, simulating a stalled peer.
        let _client = UnixStream::connect(&path).expect("connect");
        let (accepted, _) = listener.accept().expect("accept");

        let start = std::time::Instant::now();
        let result = read_request_with_timeout(accepted, Duration::from_millis(50));
        assert!(result.is_none());
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "must give up quickly instead of hanging forever"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_edit_request_waits_for_the_answer_and_reports_a_rejection() {
        let path = std::env::temp_dir()
            .join(format!(
                "winter-control-edit-test-{}-{:?}.sock",
                std::process::id(),
                thread::current().id()
            ))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind");

        let client_path = path.clone();
        let client = thread::spawn(move || request_edit(&client_path, PathBuf::from("msg")));

        // Regression: the relative name went over as given, and the instance
        // opened it against its own directory instead of the caller's.
        let expected = std::env::current_dir().expect("cwd").join("msg");
        let (accepted, _) = listener.accept().expect("accept");
        let request = read_request(accepted).expect("request");
        assert!(matches!(
            request.message,
            ControlMessage::Edit { ref path } if path == &expected
        ));
        assert!(!client.is_finished(), "the client waits for the answer");

        let mut waiter = EditWaiter::new(request.stream);
        waiter.reject();
        drop(waiter);
        assert!(!client.join().expect("joins").expect("answered"));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_a_workspace_request_carries_an_absolute_dir_and_gets_its_answer() {
        let path = std::env::temp_dir()
            .join(format!(
                "winter-control-workspace-test-{}-{:?}.sock",
                std::process::id(),
                thread::current().id()
            ))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).expect("bind");

        let client_path = path.clone();
        let client = thread::spawn(move || {
            let command = WorkspaceCommand::Add {
                dir: PathBuf::from("proj"),
                name: Some("p".to_string()),
            };
            request_workspace(&client_path, command)
        });

        let (accepted, _) = listener.accept().expect("accept");
        let request = read_request(accepted).expect("request");
        let expected = WorkspaceCommand::Add {
            dir: std::env::current_dir().expect("cwd").join("proj"),
            name: Some("p".to_string()),
        };
        assert!(matches!(
            request.message,
            ControlMessage::Workspace(ref command) if command == &expected
        ));
        let answer = WorkspaceAnswer {
            ok: false,
            text: "a workspace named p already exists".to_string(),
        };
        answer_workspace(request.stream, &answer);
        assert_eq!(client.join().expect("joins").expect("answered"), answer);

        let _ = std::fs::remove_file(&path);
    }
}

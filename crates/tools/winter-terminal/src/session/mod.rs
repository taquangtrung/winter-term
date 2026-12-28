//! Interactive terminal: a cell grid fed by a [`CombinedPerformer`]
//! (unified `vte` performer that drives both the visual grid and the block
//! parser), with bytes arriving either from a locally spawned PTY child
//! or from a named session on an external mux server.

mod byte_filter;
mod host;
mod patient;
mod performer;
mod process;
mod program;
mod reports;
mod shell;
#[cfg(target_os = "windows")]
mod win_process;

use byte_filter::{ByteFilter, Piece, SequenceMatcher};
pub use host::Host;
use patient::Patient;
use performer::CombinedPerformer;
pub use reports::{Presentation, ThemeColors};
#[cfg(target_os = "linux")]
use shell::parse_foreground_process;
#[cfg(target_os = "linux")]
use shell::parse_process_group;
use shell::resolve_shell;
pub use shell::{is_os_openable, osc52_read_response};

use std::cell::RefCell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winter_pty::{CommandBuilder, HiddenInput, NativePtySystem, PtySize, PtySystem};

#[cfg(test)]
use winter_emulator::MAX_SCROLLBACK;
use winter_emulator::{DecMode, Grid, Scrollback};

use super::block_queue::{BlockBand, BlockQueue};
use winter_base::paths::{CONTROL_SOCKET_ENV, own_control_socket_path};
use winter_base::process::spawn_pty_writer;
use winter_base::remote::{SshLogin, shared_control_path};
use winter_model::guard::{describe_panic, install_panic_hook};
use winter_mux::protocol::{AgentState, Geometry, ServerMessage};
use winter_mux::resilience::ResilientClient;

// ========================================================================
// Constants
// ========================================================================

const READ_CHUNK: usize = 4096;
/// How many read chunks may wait between the reader thread and the window.
/// Past this the reader waits, the kernel's buffer fills, and the program
/// writing waits in turn, as it would for any terminal: `yes` cannot grow the
/// queue without bound while the window is busy.
const PTY_QUEUE_CHUNKS: usize = 64;
/// The most output one drain parses. A burst larger than this is parsed over
/// several passes of the event loop, so a key pressed meanwhile (Ctrl+C
/// among them) is not stuck behind it.
const MAX_DRAIN_BYTES: usize = 512 * 1024;
/// How long a pane's width must hold still after a resize before its history
/// is rebuilt at the new width: long enough to outlast the steps of a drag,
/// short enough that the history is folded by the time one scrolls back.
const HISTORY_SETTLE_DELAY: Duration = Duration::from_millis(250);
/// How long a failed command's tab waits for the last of its output.
const READER_END_WAIT: Duration = Duration::from_millis(200);
/// How often that wait looks.
const READER_END_POLL: Duration = Duration::from_millis(2);

/// The terminal type advertised to programs (`TERM`), whose terminfo entry
/// is the contract for what this terminal implements.
const TERM_NAME: &str = "xterm-256color";

/// The programs that read a password a key at a time, unechoed, where a
/// line editor reading anything else may set the terminal the same way.
const PASSWORD_PROGRAMS: [&str; 3] = ["doas", "run0", "sudo"];

/// How a synchronized frame begins in the byte stream: the parse stops just
/// past it, so what follows can be held back.
const SYNC_OUTPUT_START: &[u8] = b"\x1b[?2026h";

/// How a synchronized frame ends in the byte stream, which is what releases the
/// bytes held back while it was drawn.
const SYNC_OUTPUT_END: &[u8] = b"\x1b[?2026l";

/// The longest a frame is held for before it is shown regardless: a program
/// that began one and never ended it must not freeze the terminal.
const SYNC_OUTPUT_TIMEOUT: Duration = Duration::from_millis(35);

/// The most bytes held for one frame, for the same reason.
const SYNC_OUTPUT_MAX_BYTES: usize = 8 * 1024 * 1024;
const BELL: u8 = 0x07;
/// Maximum time to wait for trailing line-rewrite bytes (e.g. text following
/// `\r`, `\x1b[2K`, or `\x1b[G`) before rendering an intermediate frame,
/// preventing cursor tearing and horizontal jumping during CLI progress
/// updates and spinners.
const PTY_COALESCE_TIMEOUT: Duration = Duration::from_millis(4);
const COALESCE_TAIL_MAX: usize = 16;
/// Final byte of the RIS escape sequence (`ESC c`, "Reset to Initial State").
/// `reset` sends it; a full reset must restore legacy xterm keyboard encoding.
const RIS: u8 = b'c';

/// Default grid rows reserved for a content block whose displayed height is not
/// known at emit time (markdown, SVG, HTML). Reserved in-sequence (at the
/// escape) so the shell's subsequent output flows below the block instead of
/// under it, without desyncing the shell's cursor.
pub(crate) const BLOCK_RESERVE_ROWS: usize = 12;

/// Prefix marking a terminal label as a mux session name rather than a shell
/// or command path; session restore re-attaches these terminals instead of
/// spawning a local shell.
pub const MUX_COMMAND_PREFIX: &str = "mux:";

/// Prefix marking a terminal label as `host|session` for a session attached
/// over SSH; session restore re-attaches these to the remote host instead
/// of the local mux server.
pub const MUX_REMOTE_COMMAND_PREFIX: &str = "mux-remote:";

/// Upper bound on rows an image block may reserve, so a tall image cannot eat
/// the whole screen. Raster images reserve exactly the rows they occupy, capped
/// here; the app scales them to fit the same cap.
pub const MAX_IMAGE_ROWS: usize = 24;

/// How long what [`Terminal::title_facts`] read stands before it is read
/// again: a tab strip asks every frame, and each read is a few files of
/// `/proc`.
const TITLE_FACTS_FOR: Duration = Duration::from_millis(250);

/// How long after it last printed a running command counts as working (see
/// [`Terminal::working`]). Longer than the pauses of a command that is busy
/// (a spinner's turn, a compiler between files), shorter than an agent left
/// waiting at its own prompt takes to look idle.
const WORKING_FOR: Duration = Duration::from_secs(2);

// ========================================================================
// Data Structures
// ========================================================================

/// What a terminal's tab and window titles say of it: the directory it is
/// in, the program other than the shell in its foreground, and where that
/// program's commands run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TitleFacts {
    /// The directory it is in, where known: this machine's, even while an
    /// `ssh` in it works on another.
    pub cwd: Option<String>,
    /// The host or container its commands run on.
    pub host: Host,
    /// The program in its foreground, by name; `None` while the shell is.
    pub program: Option<String>,
    /// That program and what it started under it, nearest first, by name:
    /// `make`, `cargo`, then the agent a `make dev` runs. Empty while the
    /// shell is in the foreground.
    pub programs: Vec<String>,
    /// What each shell Claude Code started among them runs: those it keeps
    /// running in the background, and while it works, the one it runs now.
    /// Linux and macOS only.
    pub shells: Vec<String>,
}

/// When a terminal's program last printed, as [`Terminal::drain_output`]
/// saw the performer's count move.
#[derive(Default)]
struct Printing {
    /// When the count last moved; `None` before anything was printed.
    at: Option<Instant>,
    /// The count as last seen.
    seen: u64,
}

/// The facts read of a terminal's processes, as last read, and when.
struct ReadFacts {
    facts: TitleFacts,
    read_at: Instant,
}

/// What becomes of a terminal's tab, once its program has been checked on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reap {
    /// The program ended as asked: close the tab.
    Close,
    /// The program is running, or its failed exit is already on screen.
    Keep,
    /// The program just failed and its exit is now written below its output:
    /// keep the tab, and redraw it.
    ShowedExit,
}

// ========================================================================
// CombinedPerformer
// ========================================================================

// ========================================================================
// Terminal
// ========================================================================

/// One interactive terminal: a terminal cell grid whose bytes arrive from a
/// local PTY or a mux session. Local PTY reads happen on a background
/// thread; the main thread drains pending output via [`Terminal::drain_output`].
pub struct Terminal {
    block_queue: BlockQueue,
    /// The shell or command path used to spawn this terminal, or the mux
    /// session label for a terminal attached to a local or SSH-remote session.
    command: String,
    combined: CombinedPerformer,
    parser: vte::Parser,
    /// Whether this terminal's program was taken over from an earlier process image
    /// and has not yet been asked to redraw (see [`Terminal::nudge_redraw`]).
    adopted: bool,
    /// What every byte bound for `parser` passes through first: it lifts out
    /// Kitty graphics commands and caps OSC strings.
    filter: ByteFilter,
    /// Watches the stream for the start of a synchronized frame.
    frame_start: SequenceMatcher,
    /// Whether the program's failed exit has been written to the screen, so
    /// the tab stays, showing it, until a key closes it.
    exit_shown: bool,
    /// What went wrong reading the output, kept for the window to tell.
    failure: Option<String>,
    /// Whether a failed exit leaves the tab open instead of closing it: set
    /// for the commands Winter runs in a tab of their own (an editor, a git
    /// command that prompts), whose last output says what went wrong. A
    /// shell's own exit closes its tab, as asked.
    keep_on_failure: bool,
    /// The rest of a frame the program began with `CSI ? 2026 h`, kept unparsed
    /// until it ends so the grid never shows the frame half drawn.
    sync_hold: Option<SyncHold>,
    /// Row remaps from grid resizes since the last [`Terminal::take_row_remaps`]:
    /// the app's own anchors (blocks drawn on the canvas, selections) must
    /// be pushed through them, the same way the terminal's internal ones already
    /// were inside [`Terminal::apply_grid_resize`].
    row_remaps: Vec<winter_emulator::RowRemap>,
    /// When a width change left the grid's history to be rebuilt (see
    /// [`Terminal::settle_history`]): pushed back by each further resize, so
    /// a drag rebuilds once, after it stops, rather than on every step.
    history_settle_at: Option<Instant>,
    /// Whether a program other than the shell held the foreground when
    /// [`Terminal::take_program_exit`] last looked.
    ran_program: bool,
    /// The command line of the last program seen in the foreground, kept
    /// after it finishes (see [`Terminal::last_command`]): noted by every
    /// look at the foreground, whoever asks.
    last_command: RefCell<Option<String>>,
    /// When the program last put text on the screen, by the performer's
    /// count of characters printed (see [`Terminal::working`]).
    printing: Printing,
    /// What the titles last read of the processes (see
    /// [`Terminal::title_facts`]).
    title_facts: RefCell<Option<ReadFacts>>,
    /// When the processes are read once more after the terminal last
    /// printed (see [`Terminal::read_facts_once_quiet`]).
    facts_due: Option<Instant>,
    /// The read of the processes for [`Terminal::title_facts`].
    facts_read: RefCell<Patient<TitleFacts>>,
    /// When the command line in the foreground was last asked for, to be
    /// noted.
    #[cfg(target_os = "linux")]
    command_noted_at: Option<Instant>,
    /// The read of the foreground program's command line (see
    /// [`Terminal::foreground_command_line`]).
    #[cfg(target_os = "linux")]
    command_read: RefCell<Patient<Option<String>>>,
    transport: TerminalTransport,
}

/// The bytes of a synchronized frame held back, and since when.
struct SyncHold {
    bytes: Vec<u8>,
    /// Watches the held bytes for the end of the frame.
    end: SequenceMatcher,
    since: Instant,
}

/// What stands in a terminal's place for its program once the real child
/// has been handed off to be ended (see `Drop for Terminal`): already ended.
#[derive(Debug)]
struct EndedChild;

impl winter_pty::ChildKiller for EndedChild {
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn winter_pty::ChildKiller + Send + Sync> {
        Box::new(EndedChild)
    }
}

impl winter_pty::Child for EndedChild {
    fn try_wait(&mut self) -> std::io::Result<Option<winter_pty::ExitStatus>> {
        Ok(Some(winter_pty::ExitStatus::with_exit_code(0)))
    }

    fn wait(&mut self) -> std::io::Result<winter_pty::ExitStatus> {
        Ok(winter_pty::ExitStatus::with_exit_code(0))
    }

    fn process_id(&self) -> Option<u32> {
        None
    }
}

/// Where a terminal's bytes come from and go to: a locally spawned PTY
/// child, or a named session owned by an external mux server.
enum TerminalTransport {
    Local {
        child: Box<dyn winter_pty::Child + Send>,
        master: Box<dyn winter_pty::MasterPty + Send>,
        rx: mpsc::Receiver<Vec<u8>>,
        /// Whether the read thread has woken the window for output not yet
        /// drained: it wakes it once per drain, however much arrives.
        woken: Arc<AtomicBool>,
        /// Input for the program, written to the PTY by a thread of its own:
        /// a program that stops reading (`sleep`, a busy build) blocks the
        /// write once the kernel's input buffer fills, and a large paste must
        /// not block the window with it.
        writer: mpsc::Sender<Vec<u8>>,
        _read_thread: Option<thread::JoinHandle<()>>,
    },
    Mux {
        /// Boxed: the client and its reconnect state are several times the
        /// size of the local variant, and every terminal would carry that.
        client: Box<ResilientClient>,
        /// How the agent in the session stands, as the server last said
        /// and the window has yet to take.
        agent: Option<AgentState>,
        /// Set once the server reports the session's process exited.
        exited: bool,
        /// Whether the server runs on this machine, so the session's
        /// processes can be read here.
        local: bool,
        /// The process id of the program the session started, as a server
        /// on this machine says when the terminal attaches.
        pid: Option<u32>,
        session: String,
    },
}

impl Terminal {
    /// Spawn the default shell under a PTY with the given grid dimensions.
    pub fn new(
        cols: usize,
        rows: usize,
        configured_shell: Option<&str>,
        max_scrollback: usize,
    ) -> anyhow::Result<Self> {
        Self::new_with_cwd(cols, rows, configured_shell, max_scrollback, None)
    }

    /// Spawn the default shell under a PTY, starting the child in `cwd` when
    /// given. Used so a split/new tab opens in the same working directory as the
    /// terminal it was spawned from instead of the process default (usually `$HOME`).
    pub fn new_with_cwd(
        cols: usize,
        rows: usize,
        configured_shell: Option<&str>,
        max_scrollback: usize,
        cwd: Option<&str>,
    ) -> anyhow::Result<Self> {
        let shell = configured_shell
            .map(|s| s.to_string())
            .or_else(|| std::env::var("WINTER_SHELL").ok())
            .or_else(|| {
                #[cfg(target_os = "windows")]
                {
                    std::env::var("COMSPEC").ok()
                }
                #[cfg(not(target_os = "windows"))]
                {
                    std::env::var("SHELL").ok()
                }
            })
            .unwrap_or_else(|| {
                #[cfg(target_os = "windows")]
                {
                    "powershell.exe".to_string()
                }
                #[cfg(target_os = "macos")]
                {
                    "/bin/zsh".to_string()
                }
                #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
                {
                    "/bin/bash".to_string()
                }
            });

        let mut command = CommandBuilder::new(resolve_shell(&shell));
        let effective_cwd = cwd.map(std::path::PathBuf::from).or({
            // Started from a shortcut, Winter's own folder is System32:
            // the home folder is a better place to begin.
            #[cfg(target_os = "windows")]
            {
                match std::env::current_dir() {
                    Ok(cur) if !cur.ends_with("System32") && !cur.ends_with("system32") => {
                        Some(cur)
                    }
                    _ => winter_base::paths::home_dir(),
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                None
            }
        });
        if let Some(dir) = effective_cwd {
            command.cwd(dir);
        }
        Self::with_command(cols, rows, command, max_scrollback)
    }

    /// Spawn `command` under a PTY with the given grid dimensions.
    pub fn with_command(
        cols: usize,
        rows: usize,
        command: CommandBuilder,
        max_scrollback: usize,
    ) -> anyhow::Result<Self> {
        let command_str = command
            .get_argv()
            .first()
            .and_then(|a| a.to_str())
            .unwrap_or("sh")
            .to_string();
        Self::with_command_labeled(cols, rows, command, max_scrollback, command_str)
    }

    fn with_command_labeled(
        cols: usize,
        rows: usize,
        mut command: CommandBuilder,
        max_scrollback: usize,
        command_str: String,
    ) -> anyhow::Result<Self> {
        for (name, value) in program_env(Reach::ThisWindow) {
            command.env(name, value);
        }

        let pty_system = NativePtySystem;
        let pair = pty_system.openpty(PtySize {
            rows: rows as u16,
            cols: cols as u16,
            pixel_width: 0,
            pixel_height: 0,
        })?;

        let child = pair.slave.spawn_command(command)?;
        drop(pair.slave);

        Self::from_pty(cols, rows, child, pair.master, max_scrollback, command_str)
    }

    /// A terminal over a pty and the child on its slave side, with the thread that
    /// reads the master and hands what it reads to [`Terminal::drain_output`].
    fn from_pty(
        cols: usize,
        rows: usize,
        child: Box<dyn winter_pty::Child + Send>,
        master: Box<dyn winter_pty::MasterPty + Send>,
        max_scrollback: usize,
        command_str: String,
    ) -> anyhow::Result<Self> {
        let reader = master.try_clone_reader()?;
        let writer = spawn_pty_writer(master.take_writer()?)?;

        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(PTY_QUEUE_CHUNKS);
        let woken = Arc::new(AtomicBool::new(false));
        let reader_woken = Arc::clone(&woken);

        // Output wakes the window at once, rather than waiting for its next
        // poll; and the end of the output too, so an exit is seen as it happens.
        let read_thread = thread::Builder::new()
            .name("winter pty read".into())
            .spawn(move || {
                let mut buf = [0u8; READ_CHUNK];
                let mut reader = reader;
                loop {
                    match std::io::Read::read(&mut reader, &mut buf) {
                        Ok(0) => break,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                        Ok(count) => {
                            if tx.send(buf[..count].to_vec()).is_err() {
                                break;
                            }
                            if !reader_woken.swap(true, Ordering::AcqRel) {
                                winter_base::wake::wake_window();
                            }
                        }
                    }
                }
                winter_base::wake::wake_window();
            })?;

        Ok(Self {
            block_queue: BlockQueue::new(),
            command: command_str,
            combined: CombinedPerformer::new(cols, rows, max_scrollback),
            parser: vte::Parser::new(),
            row_remaps: Vec::new(),
            history_settle_at: None,
            ran_program: false,
            last_command: RefCell::new(None),
            printing: Printing::default(),
            title_facts: RefCell::new(None),
            facts_due: None,
            facts_read: RefCell::default(),
            #[cfg(target_os = "linux")]
            #[cfg(target_os = "linux")]
            command_noted_at: None,
            command_read: RefCell::default(),
            exit_shown: false,
            failure: None,
            filter: ByteFilter::default(),
            frame_start: SequenceMatcher::new(SYNC_OUTPUT_START),
            keep_on_failure: false,
            sync_hold: None,
            adopted: false,
            transport: TerminalTransport::Local {
                child,
                master,
                rx,
                woken,
                writer,
                _read_thread: Some(read_thread),
            },
        })
    }

    /// A terminal over a pty and child that an earlier incarnation of this process
    /// started and handed on across `exec` (see [`Terminal::hand_over`]): `fd` is
    /// the pty's master end, still open here, and `pid` the child on the other
    /// side, still this process's child.
    #[cfg(unix)]
    pub fn adopt(
        cols: usize,
        rows: usize,
        fd: std::os::fd::RawFd,
        pid: u32,
        max_scrollback: usize,
        command: String,
    ) -> anyhow::Result<Self> {
        let master = winter_pty::unix::adopt_master(fd)?;
        let child = Box::new(winter_pty::unix::AdoptedChild::new(pid));
        Self::from_pty(cols, rows, child, master, max_scrollback, command)
    }

    /// What it takes to adopt this terminal's program in a new process image: the
    /// master descriptor, made to survive `exec`, and the child's process id.
    /// `None` for a terminal that is not a local pty.
    #[cfg(unix)]
    pub fn hand_over(&self) -> Option<(std::os::fd::RawFd, u32)> {
        let TerminalTransport::Local { master, child, .. } = &self.transport else {
            return None;
        };
        let fd = master.as_raw_fd()?;
        winter_pty::unix::keep_across_exec(fd).ok()?;
        Some((fd, child.process_id()?))
    }

    /// Take back a [`Terminal::hand_over`] whose `exec` did not happen: the
    /// PTY is closed on exec again.
    #[cfg(unix)]
    pub fn take_back(&self) {
        if let TerminalTransport::Local { master, .. } = &self.transport
            && let Some(fd) = master.as_raw_fd()
        {
            let _ = winter_pty::unix::close_on_exec(fd);
        }
    }

    /// Attach a new terminal to a named session on the default mux server.
    pub fn new_mux(
        cols: usize,
        rows: usize,
        session: &str,
        max_scrollback: usize,
    ) -> anyhow::Result<Self> {
        Self::new_mux_at(
            &winter_mux::server::default_socket_path(),
            cols,
            rows,
            session,
            max_scrollback,
        )
    }

    /// Attach a new terminal to a named session on the mux server at `path`.
    /// The session's buffered output replays into the grid as it arrives.
    pub fn new_mux_at(
        path: &str,
        cols: usize,
        rows: usize,
        session: &str,
        max_scrollback: usize,
    ) -> anyhow::Result<Self> {
        let client = ResilientClient::new(path, session);
        if !client.is_connected() {
            anyhow::bail!("could not connect to the mux server at {path}");
        }
        let mut terminal = Self {
            block_queue: BlockQueue::new(),
            command: format!("{MUX_COMMAND_PREFIX}{session}"),
            combined: CombinedPerformer::new(cols.max(1), rows.max(1), max_scrollback),
            parser: vte::Parser::new(),
            row_remaps: Vec::new(),
            history_settle_at: None,
            ran_program: false,
            last_command: RefCell::new(None),
            printing: Printing::default(),
            title_facts: RefCell::new(None),
            facts_due: None,
            facts_read: RefCell::default(),
            #[cfg(target_os = "linux")]
            #[cfg(target_os = "linux")]
            command_noted_at: None,
            command_read: RefCell::default(),
            exit_shown: false,
            failure: None,
            filter: ByteFilter::default(),
            frame_start: SequenceMatcher::new(SYNC_OUTPUT_START),
            keep_on_failure: false,
            sync_hold: None,
            adopted: false,
            transport: TerminalTransport::Mux {
                agent: None,
                client: Box::new(client),
                exited: false,
                local: true,
                pid: None,
                session: session.to_string(),
            },
        };
        // The server sizes a fresh session at its default geometry; tell
        // it this terminal's real size so the remote PTY matches the grid.
        terminal.transport_resize(cols.max(1), rows.max(1));
        Ok(terminal)
    }

    /// Attach a new terminal to a named session on a mux server reached over
    /// SSH at `host`. The session's buffered output replays into the grid
    /// as it arrives.
    pub fn new_mux_remote(
        host: &str,
        cols: usize,
        rows: usize,
        session: &str,
        max_scrollback: usize,
    ) -> anyhow::Result<Self> {
        let client = ResilientClient::new_remote(host, session);
        if !client.is_connected() {
            anyhow::bail!("could not reach '{host}' over ssh");
        }
        let mut terminal = Self {
            block_queue: BlockQueue::new(),
            command: format!("{MUX_REMOTE_COMMAND_PREFIX}{host}|{session}"),
            combined: CombinedPerformer::new(cols.max(1), rows.max(1), max_scrollback),
            parser: vte::Parser::new(),
            row_remaps: Vec::new(),
            history_settle_at: None,
            ran_program: false,
            last_command: RefCell::new(None),
            printing: Printing::default(),
            title_facts: RefCell::new(None),
            facts_due: None,
            facts_read: RefCell::default(),
            #[cfg(target_os = "linux")]
            #[cfg(target_os = "linux")]
            command_noted_at: None,
            command_read: RefCell::default(),
            exit_shown: false,
            failure: None,
            filter: ByteFilter::default(),
            frame_start: SequenceMatcher::new(SYNC_OUTPUT_START),
            keep_on_failure: false,
            sync_hold: None,
            adopted: false,
            transport: TerminalTransport::Mux {
                agent: None,
                client: Box::new(client),
                exited: false,
                local: false,
                pid: None,
                session: session.to_string(),
            },
        };
        terminal.transport_resize(cols.max(1), rows.max(1));
        Ok(terminal)
    }

    /// Drain all pending PTY output into the cell grid and block parser.
    /// Returns `true` if any output was processed.
    pub fn drain_output(&mut self) -> bool {
        let mut chunks = Vec::new();
        // Session geometry reported by the mux server (attach confirmation
        // or arbitration): applied after the transport borrow ends.
        let mut session_geometry: Option<(usize, usize)> = None;
        match &mut self.transport {
            TerminalTransport::Local { rx, woken, .. } => {
                // Cleared before the queue is read: output sent after this
                // wakes the window again, so none is left waiting.
                woken.store(false, Ordering::Release);
                let mut budget = MAX_DRAIN_BYTES;
                take_queued(rx, &mut chunks, &mut budget);
                if chunks_need_coalescing(&chunks) {
                    let deadline = Instant::now() + PTY_COALESCE_TIMEOUT;
                    while budget > 0 && chunks_need_coalescing(&chunks) {
                        let now = Instant::now();
                        if now >= deadline {
                            break;
                        }
                        match rx.recv_timeout(deadline - now) {
                            Ok(next) => {
                                budget = budget.saturating_sub(next.len());
                                chunks.push(next);
                                take_queued(rx, &mut chunks, &mut budget);
                            }
                            Err(_) => break,
                        }
                    }
                }
                // The budget spent with output perhaps still queued: that
                // output woke nothing, so ask for another turn to read it.
                if budget == 0 {
                    winter_base::wake::wake_window();
                }
            }
            TerminalTransport::Mux {
                agent,
                client,
                exited,
                local,
                pid,
                ..
            } => {
                while let Some(msg) = client.recv() {
                    match msg {
                        ServerMessage::Output { bytes, .. }
                        | ServerMessage::Scrollback { bytes, .. } => chunks.push(bytes),
                        ServerMessage::Exit { .. } => *exited = true,
                        ServerMessage::AgentState { state, .. } => *agent = Some(state),
                        // The server owns the session's real geometry: the
                        // smallest among attached clients. Snap the grid to
                        // it (letterboxing within the layout) so a stream
                        // wrapped for a smaller session doesn't double-wrap.
                        ServerMessage::Attached {
                            cols,
                            rows,
                            pid: shell,
                            ..
                        } => {
                            if *local {
                                *pid = shell;
                            }
                            session_geometry = Some((cols as usize, rows as usize));
                        }
                        ServerMessage::Resized { cols, rows, .. } => {
                            session_geometry = Some((cols as usize, rows as usize));
                        }
                        _ => {}
                    }
                }
                // All read: the server's next write wakes the window again.
                client.drained();
            }
        }
        let stale_released = self.release_stale_sync_hold();
        let got_any = !chunks.is_empty() || session_geometry.is_some() || stale_released;
        self.feed_guarded(&chunks);
        self.note_printing(Instant::now());
        if got_any {
            if self.reads_processes() {
                self.facts_due = Some(Instant::now() + TITLE_FACTS_FOR);
            }
            // A block whose reservation was somehow missed still needs a band;
            // anchor it at the cursor with the default height.
            let fallback = BlockBand {
                abs_row: self.combined.grid().absolute_cursor_row(),
                rows: BLOCK_RESERVE_ROWS,
            };
            let anchors = self.combined.take_block_anchors();
            self.block_queue
                .update(self.combined.scrollback(), fallback, &anchors);
        }
        if let Some((cols, rows)) = session_geometry {
            self.apply_grid_resize(cols, rows);
        }
        let responses = self.combined.take_pending_responses();
        if !responses.is_empty() {
            self.write(&responses);
        }
        got_any
    }

    /// The terminal output that rebuilds this terminal's screen in a fresh terminal of
    /// the same size: the grid (see [`Grid::dump_ansi`]) and the keyboard
    /// protocol the program on it negotiated, which a program asks for once
    /// at startup and would not ask for again.
    pub fn dump_screen(&self) -> Vec<u8> {
        let mut bytes = self.combined.grid().dump_ansi();
        let kitty = self.combined.kitty_flags();
        if kitty != 0 {
            bytes.extend_from_slice(format!("\x1b[>{kitty}u").as_bytes());
        }
        if let Some(mode) = self.combined.modify_other_keys() {
            bytes.extend_from_slice(format!("\x1b[>4;{mode}m").as_bytes());
        }
        bytes
    }

    /// Build this terminal's screen from a [`Terminal::dump_screen`] taken elsewhere.
    /// It goes straight to the parser, ahead of anything the program says next.
    pub fn restore_screen(&mut self, dump: &[u8]) {
        self.parser.advance(&mut self.combined, dump);
        // The dump asks nothing and anchors no blocks; clear what parsing it
        // might have queued so none of it reaches the program or the host.
        let _ = self.combined.take_pending_responses();
        let _ = self.combined.take_block_anchors();
    }

    /// Note that this terminal's program was taken over from an earlier process
    /// image, so [`Terminal::take_adopted`] reports it once.
    pub fn mark_adopted(&mut self) {
        self.adopted = true;
    }

    /// Whether the program was taken over and still owes a redraw. True once.
    pub fn take_adopted(&mut self) -> bool {
        std::mem::take(&mut self.adopted)
    }

    /// Make the program on this terminal redraw, by changing the pty's size and
    /// changing it back: the program is signalled (`SIGWINCH`) either way, and
    /// a same-size resize alone signals nothing.
    pub fn nudge_redraw(&mut self) {
        let (cols, rows) = (self.combined.grid().cols(), self.combined.grid().rows());
        self.transport_resize(cols.saturating_sub(1).max(1), rows);
        self.transport_resize(cols, rows);
    }

    /// Take `chunks` of program output into the parser under a guard: a
    /// panic in the parser or the grid (a program printing what nothing
    /// foresaw) resets the parse, drops the rest of the read, and is kept
    /// for the window to tell, so it stops this terminal's read and not
    /// every pane in the window. The screen keeps what it shows.
    fn feed_guarded(&mut self, chunks: &[Vec<u8>]) {
        self.guard_feed(|terminal| {
            for chunk in chunks {
                terminal.feed_bytes(chunk);
            }
        });
    }

    /// Run `feed` under the guard [`Terminal::feed_guarded`] keeps.
    fn guard_feed(&mut self, feed: impl FnOnce(&mut Self)) {
        install_panic_hook();
        let fed = panic::catch_unwind(AssertUnwindSafe(|| feed(self)));
        if let Err(payload) = fed {
            self.parser = vte::Parser::new();
            self.filter = ByteFilter::default();
            self.sync_hold = None;
            self.failure = Some(describe_panic(payload.as_ref()));
        }
    }

    /// What went wrong reading this terminal's output, once, since last
    /// asked: the parse was reset after it.
    pub fn take_failure(&mut self) -> Option<String> {
        self.failure.take()
    }

    /// Take program output into the parser, or into the frame being held
    /// back while the program is in the middle of a synchronized update.
    ///
    /// The parse stops just past each start of a frame, so the bytes of the
    /// frame that follow it in the same read are held rather than drawn.
    fn feed_bytes(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            if let Some(hold) = self.sync_hold.as_mut() {
                match hold.absorb(rest) {
                    Some(taken) => {
                        rest = &rest[taken..];
                        self.release_sync_hold();
                    }
                    None => return,
                }
                continue;
            }
            let (now, later) = rest.split_at(self.frame_start.find_end(rest).unwrap_or(rest.len()));
            self.parse_filtered(now);
            rest = later;
            if self.combined.grid().synchronized_output() {
                self.sync_hold = Some(SyncHold::new());
            }
        }
    }

    /// Hand `bytes` to the parser through the [`ByteFilter`], in runs, with
    /// the Kitty graphics commands it lifts out going to the performer in
    /// their place in the stream.
    fn parse_filtered(&mut self, bytes: &[u8]) {
        let Self {
            combined,
            filter,
            parser,
            ..
        } = self;
        filter.feed(bytes, &mut |piece| match piece {
            Piece::Bytes(run) => parser.advance(combined, run),
            Piece::KittyGraphics(payload) => combined.handle_kitty_graphics(&payload),
        });
    }

    /// Show the frame held back: its bytes go to the parser now, all within
    /// one drain, so a repaint sees the finished frame.
    ///
    /// They are parsed straight through, never held again: what was held runs
    /// to the first end of a frame, so a frame begun inside it ends where it
    /// does, and holding that again would only replay the same bytes, once
    /// for every start nested in them.
    fn release_sync_hold(&mut self) {
        let Some(hold) = self.sync_hold.take() else {
            return;
        };
        self.combined
            .grid_mut()
            .set_dec_mode(DecMode::SyncOutput, false);
        self.parse_filtered(&hold.bytes);
        // A frame held to its timeout or its size cap never ended; it is shown
        // now, and the next start of a frame is what holds again.
        self.combined
            .grid_mut()
            .set_dec_mode(DecMode::SyncOutput, false);
    }

    /// Show a frame that has been held longer than a frame should take.
    /// Returns `true` if a stale held frame was released.
    fn release_stale_sync_hold(&mut self) -> bool {
        let stale = self
            .sync_hold
            .as_ref()
            .is_some_and(|hold| hold.since.elapsed() >= SYNC_OUTPUT_TIMEOUT);
        if stale {
            self.release_sync_hold();
            true
        } else {
            false
        }
    }

    /// The deadline when any currently held synchronized output frame will
    /// expire and be forcibly shown, if a frame is currently being held.
    pub fn sync_hold_deadline(&self) -> Option<Instant> {
        self.sync_hold
            .as_ref()
            .map(|hold| hold.since + SYNC_OUTPUT_TIMEOUT)
    }

    /// Current Kitty keyboard protocol flags active in this terminal (0 = legacy).
    pub fn kitty_flags(&self) -> u32 {
        self.combined.kitty_flags()
    }

    /// xterm modifyOtherKeys mode: `None` = disabled, `Some(1)` or `Some(2)`.
    pub fn modify_other_keys(&self) -> Option<i64> {
        self.combined.modify_other_keys()
    }

    /// Write bytes to the PTY (keyboard input).
    pub fn write(&mut self, bytes: &[u8]) {
        match &mut self.transport {
            TerminalTransport::Local { writer, .. } => {
                let _ = writer.send(bytes.to_vec());
            }
            TerminalTransport::Mux { client, .. } => {
                let _ = client.send_input(bytes);
            }
        }
    }

    /// Resize the PTY and the cell grid. Signals the child process via
    /// `SIGWINCH` so the shell knows about the new dimensions.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        // Skip everything when the size is unchanged: a redundant SIGWINCH at
        // the same size leaves the shell's prompt/cursor untouched, and the grid
        // reflow would replace the shell's exact cursor with an approximation
        // (off by one on prompts with trailing markup), so the insert cursor
        // would land before the first typeable column.
        if cols == self.combined.grid().cols() && rows == self.combined.grid().rows() {
            return;
        }
        self.transport_resize(cols, rows);
        self.apply_grid_resize(cols, rows);
    }

    /// Size change sent to the PTY or mux server without the same-size
    /// guard above; used at attach time, when the remote PTY starts at the
    /// server's default geometry regardless of this grid's size.
    fn transport_resize(&mut self, cols: usize, rows: usize) {
        // The pixel size lets a program that reads the window size
        // (`TIOCGWINSZ`) to size images get it right without a query.
        let cell = self.combined.presentation().cell_pixels();
        let geometry = Geometry {
            cell_px: Some(cell),
            cols: grid_extent(cols),
            rows: grid_extent(rows),
        };
        match &mut self.transport {
            TerminalTransport::Local { master, .. } => {
                let _ = master.resize(PtySize {
                    rows: geometry.rows,
                    cols: geometry.cols,
                    pixel_width: cell.pixel_width(geometry.cols),
                    pixel_height: cell.pixel_height(geometry.rows),
                });
            }
            TerminalTransport::Mux { client, .. } => {
                let _ = client.resize(geometry);
            }
        }
    }

    /// Apply a grid size change: a no-op at the same size, otherwise a
    /// reflow that preserves any scrolling region the child set (restored
    /// via `CSI r` so full-screen apps keep their bounds). Used both for
    /// layout-driven resizes ([`Terminal::resize`]) and for mux
    /// session-geometry sync, where the PTY lives server-side and only the
    /// grid must follow.
    fn apply_grid_resize(&mut self, cols: usize, rows: usize) {
        if cols == self.combined.grid().cols() && rows == self.combined.grid().rows() {
            return;
        }
        let had_region = {
            let g = self.combined.grid();
            g.scroll_top() != 0 || g.scroll_bottom() != g.rows().saturating_sub(1)
        };
        let remap = self.combined.resize(cols, rows);
        // The reflow rebuilt the live screen; the queued block anchors and
        // the app's anchors (see [`Terminal::take_row_remaps`]) must follow the
        // rows their bands now occupy, or a re-wrapped line above a block
        // leaves the block drawn over it.
        if let Some(remap) = &remap {
            self.block_queue.remap_rows(remap);
            self.row_remaps.push(remap.clone());
        }
        if self.combined.grid().has_stale_history() {
            self.history_settle_at = Some(Instant::now() + HISTORY_SETTLE_DELAY);
        }
        if had_region {
            self.write(b"\x1b[r");
        }
    }

    /// Rebuild the grid's history at its new width once the size has held
    /// still for [`HISTORY_SETTLE_DELAY`] (see
    /// [`winter_emulator::Grid::rebuild_history`]), pushing every anchor
    /// through the rows it moved. Returns whether anything was rebuilt, so
    /// the caller can redraw.
    pub fn settle_history(&mut self, now: Instant) -> bool {
        if self.history_settle_at.is_none_or(|due| now < due) {
            return false;
        }
        self.history_settle_at = None;
        let Some(remap) = self.combined.rebuild_history() else {
            return false;
        };
        self.block_queue.remap_rows(&remap);
        self.row_remaps.push(remap);
        true
    }

    /// The terminal cell grid (read-only for rendering).
    pub fn grid(&self) -> &Grid {
        self.combined.grid()
    }

    /// Tell the terminal how the window shows it: the pixel cell size (so
    /// image blocks reserve the exact rows they occupy, and size queries are
    /// answered truly) and the theme's default colors (for color queries).
    /// Cheap to repeat: the pty only hears of it when the cell size changed.
    pub fn set_presentation(&mut self, presentation: Presentation) {
        let previous = self.combined.presentation().cell_pixels();
        self.combined.set_presentation(presentation);
        if presentation.cell_pixels() != previous {
            let grid = self.combined.grid();
            let (cols, rows) = (grid.cols(), grid.rows());
            self.transport_resize(cols, rows);
        }
    }

    /// The terminal cell grid (mutable, for scrollback navigation).
    pub fn grid_mut(&mut self) -> &mut Grid {
        self.combined.grid_mut()
    }

    /// The scrollback parsed so far.
    pub fn scrollback(&self) -> &Scrollback {
        self.combined.scrollback()
    }

    /// The absolute grid row (see [`Grid::to_absolute_row`]) each block of
    /// [`Self::scrollback`] starts at, index for index, never decreasing.
    pub fn block_rows(&self) -> &[usize] {
        self.combined.block_rows()
    }

    /// The grid column where the editable command line begins on the row
    /// holding the shell cursor, per OSC 133's `B` mark: the shell's own
    /// prompt decoration sits to its left. `None` when the boundary is
    /// unknown (no shell integration, or mid-draw of a fresh prompt).
    pub fn prompt_line_start(&self) -> Option<usize> {
        self.combined.prompt_line_start()
    }

    /// Advance the parser with bytes as if the program on the PTY had written
    /// them, through the same path [`Terminal::drain_output`] uses. Test-only:
    /// lets tests fake shell-integration output without a real shell.
    #[cfg(any(test, feature = "test-support"))]
    pub fn feed_program_output(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.combined, bytes);
    }

    /// Whether a command is running and working: it printed within
    /// [`WORKING_FOR`] of `now`. A program waiting for input (an agent at
    /// its own prompt) prints nothing, so it reads as idle while it waits.
    pub fn working(&self, now: Instant) -> bool {
        self.command_running() && self.working_until().is_some_and(|until| now < until)
    }

    /// When the command stops reading as working unless it prints again;
    /// `None` when it has never printed.
    pub fn working_until(&self) -> Option<Instant> {
        self.printing.at.map(|at| at + WORKING_FOR)
    }

    /// Note whether the program printed since the last look.
    fn note_printing(&mut self, now: Instant) {
        let printed = self.combined.printed();
        if printed != self.printing.seen {
            self.printing = Printing {
                at: Some(now),
                seen: printed,
            };
        }
    }

    /// Whether a command the shell started is running on the primary screen:
    /// the shell's own integration marks say so, so a shell without them, and
    /// a full-screen program that stays up by design, never read as busy.
    pub fn command_running(&self) -> bool {
        self.scrollback().shell_integration_active()
            && !self.scrollback().is_at_prompt()
            && !self.combined.grid().is_alt_screen()
    }

    /// True when no full-screen process is running. Uses the alternate screen as
    /// a proxy: full-screen apps (vim, fzf, less) enter it; the shell prompt does
    /// not. When the shell emits OSC 133 integration marks, the mark-driven
    /// phase refines this: a command owns the terminal even on the primary screen
    /// (see [`Self::is_at_prompt`]'s integration branch).
    pub fn is_at_prompt(&self) -> bool {
        // Shell-integration marks (OSC 133), when the shell emits them, are
        // authoritative: the prompt and command phases mean the shell itself
        // is waiting for input, the output phase means a command owns the
        // terminal even on the primary screen - a REPL, an agent CLI, an
        // `exec`ed program sharing the shell's process group, a mux terminal
        // whose process table lives on the server. Without marks, fall back
        // to the alt-screen heuristic.
        if self.scrollback().shell_integration_active() {
            return !self.combined.grid().is_alt_screen() && self.scrollback().is_at_prompt();
        }
        !self.combined.grid().is_alt_screen()
    }

    /// True while a foreground process other than the shell itself owns the
    /// terminal: a full-screen program (via [`Self::is_at_prompt`]) or, on Linux,
    /// any other foreground process group leader (via
    /// [`Self::foreground_process_name`]). A bare Escape in Normal mode, with
    /// nothing of Winter's to put away, is forwarded to it.
    pub fn has_foreground_process(&self) -> bool {
        !self.is_at_prompt() || self.foreground_process_name().is_some()
    }

    /// Whether the terminal is waiting for a password: reading a line it
    /// does not echo, as `su`, `passwd`, and `ssh` do, or keys it does not
    /// echo with a program that asks for one in front, as `sudo` does.
    pub fn is_waiting_for_password(&self) -> bool {
        let TerminalTransport::Local { master, .. } = &self.transport else {
            return false;
        };
        match master.hidden_input() {
            Some(HiddenInput::Lines) => true,
            Some(HiddenInput::Keys) => self
                .foreground_process_name()
                .is_some_and(|name| PASSWORD_PROGRAMS.contains(&name.as_str())),
            None => false,
        }
    }

    /// Whether bracketed paste mode (CSI ?2004h) is active.
    pub fn bracketed_paste(&self) -> bool {
        self.combined.grid().bracketed_paste()
    }

    /// Whether any mouse tracking mode is active.
    pub fn mouse_tracking(&self) -> bool {
        self.combined.grid().mouse_tracking()
    }

    /// Whether drag tracking specifically is active.
    pub fn mouse_drag_tracking(&self) -> bool {
        self.combined.grid().mouse_drag_tracking()
    }

    /// Whether the cursor keys send their application (`SS3`) forms
    /// (DECCKM, CSI ?1h).
    pub fn app_cursor_keys(&self) -> bool {
        self.combined.grid().app_cursor_keys()
    }

    /// Whether every pointer motion is reported, buttons down or not
    /// (CSI ?1003h).
    pub fn mouse_any_event(&self) -> bool {
        self.combined.grid().mouse_any_event()
    }

    /// Whether focus event mode (CSI ?1004h) is active.
    pub fn focus_event(&self) -> bool {
        self.combined.grid().focus_event()
    }

    /// Whether SGR extended mouse mode is active.
    pub fn mouse_sgr(&self) -> bool {
        self.combined.grid().mouse_sgr()
    }

    /// Take the pending window title set by OSC 0/2, if any.
    pub fn take_title(&mut self) -> Option<String> {
        self.combined.take_title()
    }

    /// Take the clipboard text from a pending `OSC 52` write, if any.
    pub fn take_clipboard_write(&mut self) -> Option<String> {
        self.combined.take_clipboard_write()
    }

    /// Take the flag raised by an `OSC 52 ; c ; ?` clipboard read query,
    /// the app layer answers it from the OS clipboard.
    pub fn take_clipboard_read(&mut self) -> bool {
        self.combined.take_clipboard_read()
    }

    /// Whether a bell character was received since the last check.
    pub fn take_bell(&mut self) -> bool {
        self.combined.take_bell()
    }

    /// How the agent in this terminal's mux session stands, if the server
    /// said since the last check: its hook reports there, since the session
    /// outlives any window.
    pub fn take_agent_state(&mut self) -> Option<AgentState> {
        match &mut self.transport {
            TerminalTransport::Mux { agent, .. } => agent.take(),
            TerminalTransport::Local { .. } => None,
        }
    }

    /// The rich blocks this terminal has emitted.
    pub fn block_queue(&self) -> &BlockQueue {
        &self.block_queue
    }

    /// Mutable access to the emitted block list.
    pub fn block_queue_mut(&mut self) -> &mut BlockQueue {
        &mut self.block_queue
    }

    /// Indices of live blocks patched since the last drain.
    pub fn drain_live_patches(&mut self) -> Vec<usize> {
        // Lent, not copied: each block holds its command's whole output.
        self.block_queue
            .drain_patched_live(self.combined.scrollback().blocks())
    }

    /// `(block_index, segment_index)` pairs of blocks elided by the
    /// scrollback's retention budget since the last call (see
    /// [`BlockQueue::take_elided`]). The texture each was drawn into can
    /// never show content again and should be dropped by the owner.
    pub fn drain_elided_blocks(&mut self) -> Vec<(usize, usize)> {
        self.block_queue.take_elided()
    }

    /// Absolute row spans the screen has erased since the last call (see
    /// [`winter_emulator::Grid::take_erased_spans`]). Any block anchored inside
    /// one has lost the rows it was drawn over and must be dropped.
    pub fn take_erased_spans(&mut self) -> Vec<(usize, usize)> {
        self.combined.grid_mut().take_erased_spans()
    }

    /// Row remaps from grid resizes since the last call (see
    /// [`winter_emulator::Grid::take_row_remap`]). The app pushes its own
    /// absolute-row anchors through each: the reflow moved the content they
    /// name, and an anchor left behind draws its block over the wrong rows.
    pub fn take_row_remaps(&mut self) -> Vec<winter_emulator::RowRemap> {
        std::mem::take(&mut self.row_remaps)
    }

    /// Grow a reserved band by inserting `extra` blank rows at absolute row
    /// `abs_row` (the first row past the band): the rows, cursor, and every
    /// block anchor at or below it shift down, so the content beneath a
    /// patched block is overdrawn by neither the block nor the shell.
    pub fn insert_band_rows(&mut self, abs_row: usize, extra: usize) {
        let Some(live_row) = self.live_band_row(abs_row) else {
            return;
        };
        self.combined.grid_mut().insert_rows_at(live_row, extra);
        self.shift_anchors_at_or_below(abs_row, extra as isize);
    }

    /// Hand `spare` rows of a reserved band back at absolute row `abs_row`
    /// (the first row the block does not need): the rows below close the gap,
    /// and the cursor and every anchor below follow them up, so a block that
    /// reserved more room than its content needed does not leave dead space
    /// above the next prompt.
    pub fn remove_band_rows(&mut self, abs_row: usize, spare: usize) {
        let Some(live_row) = self.live_band_row(abs_row) else {
            return;
        };
        self.combined.grid_mut().remove_rows_at(live_row, spare);
        self.shift_anchors_at_or_below(abs_row, -(spare as isize));
    }

    /// The live grid row absolute `abs_row` names, or `None` when it is not a
    /// live row at all: the grid can only insert into or delete from its live
    /// rows, so a band whose tail has scrolled into history is no longer
    /// resizable and the block is clipped to what it has instead.
    fn live_band_row(&self, abs_row: usize) -> Option<usize> {
        let grid = self.combined.grid();
        let live_row = abs_row.checked_sub(grid.absolute_live_top())?;
        (live_row < grid.rows()).then_some(live_row)
    }

    /// Move every anchor at or below absolute `row` by `delta`, keeping the
    /// pending anchors and the queued entries pointing at the same content.
    fn shift_anchors_at_or_below(&mut self, row: usize, delta: isize) {
        self.combined.shift_block_anchors(row, delta);
        self.block_queue.shift_rows_at_or_below(row, delta);
    }

    /// Keep this terminal's tab open, showing its program's last output, if
    /// the program fails (see [`Terminal::reap`]).
    pub fn keep_on_failure(&mut self) {
        self.keep_on_failure = true;
    }

    /// Whether the program's failed exit is on screen, waiting for a key to
    /// close the tab.
    pub fn is_exit_shown(&self) -> bool {
        self.exit_shown
    }

    /// Check on the program and say what becomes of its tab. A program kept
    /// on failure that failed has its output read to the end and its exit
    /// written beneath it, rather than the tab closing over the message that
    /// says what went wrong.
    pub fn reap(&mut self) -> Reap {
        if self.exit_shown {
            return Reap::Keep;
        }
        let failure = match &mut self.transport {
            TerminalTransport::Local { child, .. } => match child.try_wait() {
                Ok(None) => return Reap::Keep,
                Ok(Some(status)) => (!status.success()).then(|| status.exit_code()),
                Err(_) => None,
            },
            TerminalTransport::Mux { exited, .. } => match *exited {
                true => None,
                false => return Reap::Keep,
            },
        };
        match failure.filter(|_| self.keep_on_failure) {
            Some(code) => {
                // The program can be gone before the reader thread has queued
                // the last of what it wrote, the very lines that say why.
                self.await_reader_end(READER_END_WAIT);
                self.drain_output();
                let note = format!(
                    "\r\n[{} exited with code {code}: press any key to close]\r\n",
                    self.command
                );
                self.feed_bytes(note.as_bytes());
                self.exit_shown = true;
                Reap::ShowedExit
            }
            None => Reap::Close,
        }
    }

    /// Wait, at most `limit`, for the reader thread to reach the end of the
    /// program's output, so a drain after it takes all of it. Bounded: a
    /// program that left a child holding the PTY never reaches the end.
    fn await_reader_end(&self, limit: Duration) {
        let TerminalTransport::Local {
            _read_thread: Some(reader),
            ..
        } = &self.transport
        else {
            return;
        };
        let deadline = Instant::now() + limit;
        while !reader.is_finished() && Instant::now() < deadline {
            thread::sleep(READER_END_POLL);
        }
    }

    /// The program's process id, where it runs on this machine: the
    /// terminal's own child, or the program a mux session on this machine
    /// started, as its server said.
    pub fn child_pid(&self) -> Option<u32> {
        match &self.transport {
            TerminalTransport::Local { child, .. } => child.process_id(),
            TerminalTransport::Mux { pid, .. } => *pid,
        }
    }

    /// Whether the child process has exited.
    pub fn is_alive(&mut self) -> bool {
        match &mut self.transport {
            TerminalTransport::Local { child, .. } => match child.try_wait() {
                Ok(Some(_)) => false,
                Ok(None) => true,
                Err(_) => false,
            },
            TerminalTransport::Mux { exited, .. } => !*exited,
        }
    }

    /// The shell or command path used to spawn this terminal.
    pub fn shell_command(&self) -> &str {
        &self.command
    }

    /// Whether the window must read this terminal on a timer, since
    /// nothing wakes it when output comes: a mux terminal reached over ssh,
    /// or one whose connection is down and is being retried. A terminal of
    /// its own, and one attached to the local server, wake the window.
    pub fn polls_for_output(&self) -> bool {
        match &self.transport {
            TerminalTransport::Local { .. } => false,
            TerminalTransport::Mux { client, .. } => !client.wakes_on_output(),
        }
    }

    /// The mux session this terminal is attached to, if any.
    pub fn mux_session(&self) -> Option<&str> {
        match &self.transport {
            TerminalTransport::Mux { session, .. } => Some(session),
            TerminalTransport::Local { .. } => None,
        }
    }

    /// Working directory of the foreground process running in this terminal.
    /// On Linux this reads `/proc/{pid}/cwd`; returns `None` on other
    /// platforms, for a mux terminal whose server runs elsewhere, or when
    /// the PID is not available.
    pub fn cwd(&self) -> Option<String> {
        if let Some(cwd) = self.combined.cwd() {
            return Some(cwd);
        }
        self.reads_processes()
            .then(|| self.child_pid())
            .flatten()
            .and_then(directory_of)
    }

    /// Name of the foreground process running in this terminal, if any: the
    /// program its command line runs, past a wrapper such as `sudo`, or the
    /// script an interpreter runs (see `program::program_name`). A mux
    /// terminal whose server runs elsewhere has no local foreground
    /// process, so it reports none.
    pub fn foreground_process_name(&self) -> Option<String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            process::program_of(self.foreground_leader()?)
        }
        #[cfg(target_os = "windows")]
        {
            self.foreground_programs().into_iter().next()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            None
        }
    }

    /// Whether this machine can read what runs in this terminal, so that
    /// [`Self::foreground_programs`] being empty means only the shell runs:
    /// not for a mux terminal whose server runs elsewhere, nor for any mux
    /// terminal off Linux.
    pub fn reads_processes(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.child_pid().is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            matches!(self.transport, TerminalTransport::Local { .. })
        }
    }

    /// The program in this terminal's foreground and what it started under
    /// it, nearest first, by name: `make`, `cargo`, then the agent a
    /// `make dev` runs. Empty at the prompt, and for a mux terminal whose
    /// server runs elsewhere.
    pub fn foreground_programs(&self) -> Vec<String> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.foreground_leader()
                .map(|leader| process::read_under(leader).programs)
                .unwrap_or_default()
        }
        #[cfg(target_os = "windows")]
        {
            let TerminalTransport::Local { child, .. } = &self.transport else {
                return Vec::new();
            };
            child
                .process_id()
                .map(process::programs_under_shell)
                .unwrap_or_default()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            Vec::new()
        }
    }

    /// The process leading this terminal's foreground, while a program other
    /// than the shell owns it, such as an agent's: Linux and macOS, `None`
    /// elsewhere.
    pub fn foreground_pid(&self) -> Option<u32> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            self.foreground_leader()
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            None
        }
    }

    /// The leader of the process group in this terminal's foreground, while
    /// one other than the shell's owns it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn foreground_leader(&self) -> Option<u32> {
        #[cfg(target_os = "linux")]
        {
            self.foreground_group()
                .and_then(|group| u32::try_from(group).ok())
        }
        #[cfg(target_os = "macos")]
        {
            let TerminalTransport::Local { child, master, .. } = &self.transport else {
                return None;
            };
            process::foreground_leader(master.as_raw_fd()?, child.process_id()?)
        }
    }

    /// The process group of the program in this terminal's foreground, its
    /// leader's process id, while one other than the shell owns it. Only
    /// Linux says, and not for a mux terminal whose server runs elsewhere.
    pub fn foreground_group(&self) -> Option<i32> {
        #[cfg(target_os = "linux")]
        {
            let shell_pid = self.child_pid()?;
            let stat = std::fs::read_to_string(format!("/proc/{shell_pid}/stat")).ok()?;
            parse_foreground_process(&stat)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// What the tab and window titles say of this terminal. What is read of
    /// the processes is read again only once [`TITLE_FACTS_FOR`] has passed
    /// since the last read, or a program was seen to finish (see
    /// [`Self::take_program_exit`]); the directory the shell reports itself
    /// (OSC 7) costs nothing to read, so a `cd` shows at once.
    pub fn title_facts(&self) -> TitleFacts {
        let now = Instant::now();
        let fresh = self
            .title_facts
            .borrow()
            .as_ref()
            .filter(|read| now < read.read_at + TITLE_FACTS_FOR)
            .map(|read| read.facts.clone());
        if let Some(mut facts) = fresh {
            facts.cwd = self.combined.cwd().or(facts.cwd);
            return facts;
        }
        let known = self.title_facts.borrow().is_some();
        let reader = self.facts_reader();
        let read = match known {
            true => self.facts_read.borrow_mut().ask_ahead(reader),
            false => self.facts_read.borrow_mut().ask(reader),
        };
        let mut facts = match (read, self.title_facts.take()) {
            (Some(facts), _) => facts,
            // Still reading: what was last read stands until it is done.
            (None, Some(last)) => last.facts,
            (None, None) => TitleFacts::unread(self.remote_host()),
        };
        *self.title_facts.borrow_mut() = Some(ReadFacts {
            facts: facts.clone(),
            read_at: now,
        });
        facts.cwd = self.combined.cwd().or(facts.cwd);
        facts
    }

    /// Take what a read of the processes too slow to wait for has said
    /// since; whether that changed what the titles say.
    pub fn take_late_facts(&mut self) -> bool {
        match self.facts_read.get_mut().take_late() {
            Some(facts) => self.keep_facts(facts),
            None => false,
        }
    }

    /// Read the processes once more after the terminal has gone quiet:
    /// what was read as it printed may be from before the program printing
    /// had started, and nothing later would ask again. Whether that changed
    /// what the titles say; one still read then is left to
    /// [`Self::take_late_facts`].
    pub fn read_facts_once_quiet(&mut self, now: Instant) -> bool {
        if self.facts_due.is_none_or(|due| now < due) {
            return false;
        }
        // One begun before is of before too: another follows it.
        let is_reading = self.facts_read.get_mut().is_running();
        self.facts_due = is_reading.then(|| now + TITLE_FACTS_FOR);
        let reader = self.facts_reader();
        match self.facts_read.get_mut().ask_ahead(reader) {
            Some(facts) => self.keep_facts(facts),
            None => false,
        }
    }

    /// When [`Self::read_facts_once_quiet`] is next to read.
    pub fn facts_due(&self) -> Option<Instant> {
        self.facts_due
    }

    /// Keep `facts`, just read; whether they changed.
    fn keep_facts(&mut self, facts: TitleFacts) -> bool {
        let read = ReadFacts {
            facts,
            read_at: Instant::now(),
        };
        let last = self.title_facts.get_mut();
        let changed = last.as_ref().is_none_or(|last| last.facts != read.facts);
        *last = Some(read);
        changed
    }

    /// What reads this terminal's facts of its processes, away from it.
    fn facts_reader(&self) -> impl FnOnce() -> TitleFacts + Send + 'static {
        let host = self.remote_host();
        let shell = self.reads_processes().then(|| self.child_pid()).flatten();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let leader = self.foreground_leader();
        move || {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let under = leader.map(process::read_under).unwrap_or_default();
            #[cfg(target_os = "windows")]
            let under = process::Under {
                programs: shell.map(process::programs_under_shell).unwrap_or_default(),
                shells: Vec::new(),
            };
            #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
            let under = process::Under::default();
            TitleFacts {
                cwd: shell.and_then(directory_of),
                host: host.unwrap_or_else(|| host_under(shell)),
                program: under.programs.first().cloned(),
                programs: under.programs,
                shells: under.shells,
            }
        }
    }

    /// Whether the program in the foreground has finished since the last
    /// look, the shell back in its place: the title it set is stale then,
    /// the shell's to set again.
    pub fn take_program_exit(&mut self) -> bool {
        let running = self.is_program_in_foreground();
        // Noted for [`Self::last_command`], now and then: this is asked at
        // each output, and an agent's spinner prints many times a second.
        #[cfg(target_os = "linux")]
        self.note_command(running);
        let exited = std::mem::replace(&mut self.ran_program, running) && !running;
        if exited {
            self.title_facts.take();
        }
        exited
    }

    /// Note the command line of the program in the foreground, if one is
    /// `running`, without waiting for it to be read.
    #[cfg(target_os = "linux")]
    fn note_command(&mut self, running: bool) {
        let mut line = self.command_read.get_mut().take_late();
        let now = Instant::now();
        let is_due = self
            .command_noted_at
            .is_none_or(|at| now >= at + TITLE_FACTS_FOR);
        if let Some(leader) = self.foreground_leader().filter(|_| running && is_due) {
            self.command_noted_at = Some(now);
            let read = self
                .command_read
                .get_mut()
                .ask_ahead(move || command_line_of(leader));
            line = read.or(line);
        }
        if let Some(Some(line)) = line {
            *self.last_command.get_mut() = Some(line);
        }
    }

    /// Whether a program other than the shell owns the foreground. Only
    /// Linux says.
    fn is_program_in_foreground(&self) -> bool {
        self.foreground_group().is_some()
    }

    /// The command line of the program in the foreground, its arguments
    /// quoted where they hold spaces (`sleep 600`), while one other than the
    /// shell owns it: read of the processes, so no shell integration is
    /// needed. Only Linux says.
    pub fn foreground_command_line(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            let leader = u32::try_from(self.foreground_group()?).ok()?;
            let read = self
                .command_read
                .borrow_mut()
                .ask(move || command_line_of(leader));
            // Still being read: what was last noted stands until it is.
            let Some(line) = read else {
                return self.last_command();
            };
            let line = line?;
            *self.last_command.borrow_mut() = Some(line.clone());
            Some(line)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    /// The command line of the last program seen in the foreground, kept
    /// after it finishes: what the terminal last ran, as its processes
    /// said. A program that starts and ends between two looks (on output,
    /// or the window asking), as `ls` can, is not seen, nor is a builtin.
    pub fn last_command(&self) -> Option<String> {
        self.last_command.borrow().clone()
    }

    /// Names of every process in this terminal's foreground process group:
    /// the leader [`Self::foreground_process_name`] reports, and what it
    /// started in the same group, such as the program a `make dev` runs under
    /// `make`. Empty for a terminal at its prompt, or a mux terminal whose
    /// server runs elsewhere.
    pub fn foreground_group_names(&self) -> Vec<String> {
        #[cfg(target_os = "linux")]
        {
            let Some(shell_pid) = self.child_pid() else {
                return Vec::new();
            };
            let Some(tpgid) = std::fs::read_to_string(format!("/proc/{shell_pid}/stat"))
                .ok()
                .and_then(|stat| parse_foreground_process(&stat))
            else {
                return Vec::new();
            };
            let Ok(entries) = std::fs::read_dir("/proc") else {
                return Vec::new();
            };
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().parse::<u32>().is_ok())
                .filter(|entry| {
                    std::fs::read_to_string(entry.path().join("stat"))
                        .ok()
                        .and_then(|stat| parse_process_group(&stat))
                        == Some(tpgid)
                })
                .filter_map(|entry| std::fs::read_to_string(entry.path().join("comm")).ok())
                .map(|comm| comm.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Vec::new()
        }
    }

    /// Where this terminal's commands run: the host a remote mux session or
    /// a foreground `ssh` reaches, the container a foreground `docker exec`
    /// enters, or else this machine.
    pub fn host(&self) -> Host {
        self.remote_host()
            .unwrap_or_else(|| host_under(self.child_pid()))
    }

    /// The host this terminal's mux session is on, when it is on another.
    fn remote_host(&self) -> Option<Host> {
        match &self.transport {
            TerminalTransport::Mux { client, .. } => {
                client.remote_host().map(|host| Host::Ssh(host.to_string()))
            }
            TerminalTransport::Local { .. } => None,
        }
    }

    /// How this terminal is logged in to a host over ssh, to log in there
    /// again: by the `ssh` in its foreground, or the one it was opened to
    /// run, or the host its remote mux session is on. `None` while it is
    /// logged in to none; only Linux says for an `ssh`.
    pub fn ssh_login(&self) -> Option<SshLogin> {
        if let TerminalTransport::Mux { client, .. } = &self.transport
            && let Some(host) = client.remote_host()
        {
            let argv = ["ssh", "--", host].map(str::to_string);
            return host::login_of_command(&argv);
        }
        #[cfg(target_os = "linux")]
        {
            let leader = self.foreground_pid().or_else(|| self.child_pid())?;
            let cmdline = std::fs::read(format!("/proc/{leader}/cmdline")).ok()?;
            let mut login = host::login_of_command(&command_args(&cmdline))?;
            login.dir = std::fs::read_link(format!("/proc/{leader}/cwd")).ok();
            Some(login)
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

/// The directory the process `pid` is in, where the system says.
fn directory_of(pid: u32) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        win_process::query_process_cwd(pid)
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd"))
            .ok()
            .and_then(|dir| dir.into_os_string().into_string().ok())
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = pid;
        None
    }
}

/// Where the program in the foreground of the shell `shell` runs commands.
fn host_under(shell: Option<u32>) -> Host {
    shell
        .and_then(foreground_command)
        .map_or(Host::Local, |argv| host::host_of_command(&argv))
}

/// The command line of the program in the foreground of the shell `shell_pid`
/// runs, or `None` when the shell itself is (or the platform cannot say).
fn foreground_command(shell_pid: u32) -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{shell_pid}/stat")).ok()?;
        let tpgid = parse_foreground_process(&stat)?;
        let cmdline = std::fs::read(format!("/proc/{tpgid}/cmdline")).ok()?;
        Some(command_args(&cmdline))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = shell_pid;
        None
    }
}

/// The command line of the process `pid`, or its program's name where it
/// has none.
#[cfg(target_os = "linux")]
fn command_line_of(pid: u32) -> Option<String> {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let line = command_line(&command_args(&cmdline));
    match line.is_empty() {
        true => process::program_of(pid),
        false => Some(line),
    }
}

/// `args` as one line, as they were typed: each that is empty or holds
/// whitespace or a quote in single quotes.
#[cfg(target_os = "linux")]
fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            let plain = !arg.is_empty()
                && !arg
                    .chars()
                    .any(|c| c.is_whitespace() || c == '\'' || c == '"');
            match plain {
                true => arg.clone(),
                false => format!("'{}'", arg.replace('\'', "'\\''")),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The arguments of a `/proc/<pid>/cmdline`, which ends each with a NUL.
#[cfg(target_os = "linux")]
fn command_args(cmdline: &[u8]) -> Vec<String> {
    cmdline
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

// ========================================================================
// SyncHold
// ========================================================================

impl SyncHold {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            end: SequenceMatcher::new(SYNC_OUTPUT_END),
            since: Instant::now(),
        }
    }

    /// Hold what of `bytes` belongs to the frame. `Some` with how many bytes
    /// that was when the frame is now done, by its end or by growing past
    /// [`SYNC_OUTPUT_MAX_BYTES`]; `None` when all of them were held and the
    /// frame goes on.
    fn absorb(&mut self, bytes: &[u8]) -> Option<usize> {
        let taken = self.end.find_end(bytes);
        let held = &bytes[..taken.unwrap_or(bytes.len())];
        self.bytes.extend_from_slice(held);
        match taken {
            Some(taken) => Some(taken),
            None if self.bytes.len() > SYNC_OUTPUT_MAX_BYTES => Some(bytes.len()),
            None => None,
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let TerminalTransport::Local { child, .. } = &mut self.transport {
            // Ending a program takes time (SIGHUP, a grace period, then
            // SIGKILL), and every pane closed or quit waited it out on the UI
            // thread. The real child goes to a thread of its own to be ended
            // and reaped; an already-ended stand-in takes its place here.
            let mut ending = std::mem::replace(child, Box::new(EndedChild));
            let reaper = thread::Builder::new()
                .name("winter pty reap".into())
                .spawn(move || {
                    let _ = ending.kill();
                    let _ = ending.wait();
                });
            if let Err(e) = reaper {
                eprintln!("winter: could not end a pane's program: {e}");
            }
        }
        // A mux terminal detaches implicitly: dropping the client closes the
        // connection, and the session keeps running server-side.
    }
}

// ========================================================================
// TitleFacts
// ========================================================================

impl TitleFacts {
    /// What is said before anything is read of a terminal on `host`, this
    /// machine where there is none.
    fn unread(host: Option<Host>) -> Self {
        Self {
            cwd: None,
            host: host.unwrap_or(Host::Local),
            program: None,
            programs: Vec::new(),
            shells: Vec::new(),
        }
    }
}

// ========================================================================
// GIT_EDITOR
// ========================================================================

/// Which window a command run in a terminal reaches (`winter workspace`,
/// the editor git opens).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Whichever window holds the shared control socket: for a mux session,
    /// which outlives the window that started it.
    AnyWindow,
    /// The window the terminal is in.
    ThisWindow,
}

/// What Linux appends to the path of a running binary whose file was removed
/// or replaced.
const DELETED_EXE_NOTE: &str = " (deleted)";

/// The variable that tells the shell integration to share the connections of
/// `ssh` run in a terminal, and where their sockets go; empty for not to.
const SSH_CONTROL_PATH_ENV: &str = "WINTER_SSH_CONTROL_PATH";

/// Whether terminals started from now on share their SSH connections.
static SHARES_SSH: AtomicBool = AtomicBool::new(false);

/// Have `ssh` run in the terminals started from now on share its connection
/// with Winter, or not.
pub fn share_ssh_connections(share: bool) {
    SHARES_SSH.store(share, Ordering::Relaxed);
}

/// What tells the shell integration where `shared` SSH connections go. Not
/// sharing, it takes back what Winter itself was started with (`inherited`),
/// from a terminal of a Winter that shares.
fn ssh_sharing_env(shared: Option<String>, inherited: bool) -> Option<(String, String)> {
    shared
        .or_else(|| inherited.then(String::new))
        .map(|path| (SSH_CONTROL_PATH_ENV.to_string(), path))
}

/// The `GIT_EDITOR` that makes `git commit` in a terminal edit its message in
/// Winter's own editor: this binary's `--edit-wait`, aimed at this window's
/// own control socket so the editor opens in the window the commit started
/// in, quoted for the shell git runs it through. `None` when the binary's path
/// is not known.
pub fn git_editor_command() -> Option<String> {
    git_editor_reaching(Reach::ThisWindow)
}

/// The `GIT_EDITOR` that opens the message in the window `reach` says.
fn git_editor_reaching(reach: Reach) -> Option<String> {
    let exe = shell_quote(&runnable_current_exe()?.to_string_lossy());
    Some(match reach {
        Reach::AnyWindow => format!("{exe} --edit-wait"),
        Reach::ThisWindow => format!(
            "{exe} --edit-wait --socket {}",
            shell_quote(&own_control_socket_path())
        ),
    })
}

/// The environment a program in one of Winter's terminals runs with, over
/// the one Winter was started with: what tells it it runs in Winter (so a
/// capability-detecting editor draws rich blocks rather than the plain-text
/// fallback), the terminal it talks to, and the editor git opens. Which
/// window a command run in it reaches is `reach`'s.
pub fn program_env(reach: Reach) -> Vec<(String, String)> {
    let mut env = vec![
        ("TERM_PROGRAM".to_string(), "winter".to_string()),
        (
            "TERM_PROGRAM_VERSION".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
        ),
        ("WINTER".to_string(), "1".to_string()),
        ("TERM".to_string(), TERM_NAME.to_string()),
        ("COLORTERM".to_string(), "truecolor".to_string()),
    ];
    // Which window the shell is in, so `winter workspace` run in it acts on
    // this window rather than on whichever was launched first.
    if reach == Reach::ThisWindow {
        env.push((CONTROL_SOCKET_ENV.to_string(), own_control_socket_path()));
    }
    env.extend(ssh_sharing_env(
        SHARES_SSH
            .load(Ordering::Relaxed)
            .then(shared_control_path)
            .flatten(),
        std::env::var_os(SSH_CONTROL_PATH_ENV).is_some(),
    ));
    if let Some(editor) = git_editor_reaching(reach) {
        env.push(("GIT_EDITOR".to_string(), editor));
        // Git announces that it is waiting for an editor it does not know
        // to be a terminal one. Winter's is in a tab of its own, so the
        // line only tells a reader what the tabs already show.
        env.extend(quiet_editor_config(
            std::env::var("GIT_CONFIG_COUNT").ok().as_deref(),
        ));
    }
    env
}

/// The environment that tells git not to print its "waiting for your editor"
/// hint, as one more entry after the `existing` count of config entries the
/// environment already carries, so a user's own are kept. Git before 2.31
/// does not read these and prints the hint anyway.
fn quiet_editor_config(existing: Option<&str>) -> Vec<(String, String)> {
    let count = existing
        .and_then(|n| n.trim().parse::<usize>().ok())
        .unwrap_or(0);
    vec![
        ("GIT_CONFIG_COUNT".to_string(), (count + 1).to_string()),
        (
            format!("GIT_CONFIG_KEY_{count}"),
            "advice.waitingForEditor".to_string(),
        ),
        (format!("GIT_CONFIG_VALUE_{count}"), "false".to_string()),
    ]
}

/// The path of the running binary as something that can be run again. When the
/// binary was replaced on disk after this process started (an install over a
/// running window), Linux reports the old file as `<path> (deleted)`, which
/// names nothing; the path without the note is where the replacement now is.
pub fn runnable_current_exe() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(std::path::PathBuf::from(replaced_exe_path(
        &exe.to_string_lossy(),
    )))
}

fn replaced_exe_path(path: &str) -> String {
    path.strip_suffix(DELETED_EXE_NOTE)
        .unwrap_or(path)
        .to_string()
}

/// `text` as one word for a POSIX shell.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

// ========================================================================
// Line Rewrite Coalescing
// ========================================================================

/// Whether `slice` ends with a line-rewrite or cursor-reset control sequence
/// (such as `\r`, `\x1b[2K`, `\x1b[G`, or a cut-off escape sequence) that is
/// typically followed immediately by the replacement text of a progress bar
/// or spinner.
fn is_line_rewrite_pending(slice: &[u8]) -> bool {
    if slice.is_empty() || slice.ends_with(b"\n") {
        return false;
    }
    slice.ends_with(b"\r")
        || slice.ends_with(b"\x1b[K")
        || slice.ends_with(b"\x1b[0K")
        || slice.ends_with(b"\x1b[2K")
        || slice.ends_with(b"\x1b[G")
        || slice.ends_with(b"\x1b[0G")
        || slice.ends_with(b"\x1b[1G")
        || slice.ends_with(b"\x1b[?25l")
        || slice.ends_with(b"\x1b")
        || slice.ends_with(b"\x1b[")
        || slice.ends_with(b"\x1b[?")
}

/// A grid dimension as the PTY's 16-bit field, saturating rather than
/// wrapping for an absurd size.
fn grid_extent(cells: usize) -> u16 {
    u16::try_from(cells).unwrap_or(u16::MAX)
}

/// Move what `rx` holds into `chunks` until it is empty or `budget` is spent,
/// taking the spent bytes off `budget`. What is left waits for the next drain.
fn take_queued(rx: &mpsc::Receiver<Vec<u8>>, chunks: &mut Vec<Vec<u8>>, budget: &mut usize) {
    while *budget > 0 {
        let Ok(chunk) = rx.try_recv() else {
            return;
        };
        *budget = budget.saturating_sub(chunk.len());
        chunks.push(chunk);
    }
}

/// Inspect the trailing bytes across `chunks` to determine if a line rewrite
/// or cursor reset is in progress and more bytes should be coalesced before
/// rendering a frame.
fn chunks_need_coalescing(chunks: &[Vec<u8>]) -> bool {
    let mut tail = [0u8; COALESCE_TAIL_MAX];
    let mut count = 0;
    for chunk in chunks.iter().rev() {
        for &b in chunk.iter().rev() {
            if count < COALESCE_TAIL_MAX {
                tail[COALESCE_TAIL_MAX - 1 - count] = b;
                count += 1;
            } else {
                break;
            }
        }
        if count >= COALESCE_TAIL_MAX {
            break;
        }
    }
    if count == 0 {
        return false;
    }
    is_line_rewrite_pending(&tail[COALESCE_TAIL_MAX - count..])
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn test_a_command_line_quotes_only_the_arguments_that_need_it() {
        let line = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|arg| arg.to_string()).collect();
            super::command_line(&args)
        };
        assert_eq!(line(&["sleep", "600"]), "sleep 600");
        assert_eq!(
            line(&["git", "commit", "-m", "fix it", ""]),
            "git commit -m 'fix it' ''"
        );
        assert_eq!(line(&["echo", "it's"]), r"echo 'it'\''s'");
    }

    #[test]
    fn test_the_editor_hint_is_switched_off_after_the_users_own_config() {
        // The new entry goes after any already in the environment, or it
        // would replace the first of them.
        let env = quiet_editor_config(Some("2"));
        assert_eq!(env[0], ("GIT_CONFIG_COUNT".into(), "3".into()));
        assert_eq!(
            env[1],
            ("GIT_CONFIG_KEY_2".into(), "advice.waitingForEditor".into())
        );
        assert_eq!(env[2], ("GIT_CONFIG_VALUE_2".into(), "false".into()));
        assert_eq!(quiet_editor_config(None)[0].1, "1");
        assert_eq!(quiet_editor_config(Some("junk"))[1].0, "GIT_CONFIG_KEY_0");
    }

    use super::*;

    #[test]
    fn test_a_pane_rebuilt_from_a_screen_dump_has_the_text_and_the_keyboard_protocol() {
        let mut old = quiet_pane();
        feed(
            &mut old,
            b"history one\r\nhistory two\r\n\x1b[>7u\x1b[>4;2m\x1b[1mprompt\x1b[0m> typed",
        );
        let dump = old.dump_screen();

        let mut new = quiet_pane();
        new.restore_screen(&dump);

        assert_eq!(new.grid().to_text(), old.grid().to_text());
        assert_eq!(new.grid().cursor(), old.grid().cursor());
        assert_eq!(new.kitty_flags(), old.kitty_flags());
        assert_eq!(new.kitty_flags(), 7);
        assert_eq!(new.modify_other_keys(), Some(2));
        assert_eq!(new.grid().scrollback_len(), old.grid().scrollback_len());
    }

    #[cfg(unix)]
    #[test]
    fn test_a_pane_adopted_from_a_raw_pty_reads_and_writes_it_and_tracks_its_child() {
        // Stand in for the old process image: a pty and a child on it, of
        // which only the master descriptor and the child's id are carried on.
        let pair = NativePtySystem
            .openpty(PtySize {
                rows: 4,
                cols: 20,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");
        let child = pair
            .slave
            .spawn_command(CommandBuilder::new("cat"))
            .expect("spawn");
        let pid = child.process_id().expect("pid");
        let raw = pair.master.as_raw_fd().expect("master fd");
        // The old image's handle is forgotten, not closed: the descriptor is
        // the adopting terminal's from here, as it is after an `exec`.
        std::mem::forget(pair.master);
        drop(pair.slave);

        let mut terminal =
            Terminal::adopt(20, 4, raw, pid, MAX_SCROLLBACK, "cat".into()).expect("adopts");
        assert!(terminal.is_alive(), "the adopted child is still running");
        terminal.write(b"hello\n");
        let deadline = std::time::Instant::now() + PTY_WAIT;
        let mut text = String::new();
        while std::time::Instant::now() < deadline {
            terminal.drain_output();
            text = terminal.grid().to_text();
            if text.contains("hello") {
                break;
            }
            thread::sleep(POLL_STEP);
        }
        assert!(text.contains("hello"), "the program answered: {text}");
        assert_eq!(terminal.hand_over().map(|(_, id)| id), Some(pid));
    }

    #[test]
    fn test_a_binary_replaced_while_running_is_run_from_its_path_not_its_deleted_note() {
        // Regression: after an install over the running window, new terminals got
        // `GIT_EDITOR='/usr/bin/winter (deleted)' --edit-wait`, which git could
        // not run, so `git commit` never reached the commit editor.
        assert_eq!(
            replaced_exe_path("/usr/bin/winter (deleted)"),
            "/usr/bin/winter"
        );
        assert_eq!(replaced_exe_path("/usr/bin/winter"), "/usr/bin/winter");
    }

    #[test]
    fn test_a_terminal_not_sharing_ssh_takes_back_what_winter_was_started_with() {
        let value = |shared: Option<&str>, inherited| {
            ssh_sharing_env(shared.map(str::to_string), inherited).map(|(_, value)| value)
        };
        assert_eq!(
            value(Some("/run/ssh/%C"), true).as_deref(),
            Some("/run/ssh/%C")
        );
        assert_eq!(value(None, false), None, "nothing to say");
        assert_eq!(value(None, true).as_deref(), Some(""), "set to nothing");
    }

    #[test]
    fn test_git_editor_reaches_this_window_not_the_first_one_launched() {
        // Regression: `--edit-wait` went to the shared control socket, which
        // the first window owns, so a commit started in a second window had
        // its message edited in the first.
        let editor = git_editor_command().expect("the binary's path is known");
        assert!(
            editor.ends_with(&format!(
                "--edit-wait --socket {}",
                shell_quote(&own_control_socket_path())
            )),
            "{editor}"
        );
    }

    #[test]
    fn test_shell_quote_keeps_spaces_and_single_quotes_in_one_word() {
        assert_eq!(shell_quote("/opt/my app/winter"), "'/opt/my app/winter'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }

    /// How long a test waits for a child process to produce what it was asked
    /// for. Generous, because every wait below breaks out as soon as the output
    /// arrives: the ceiling only has to survive a machine under load.
    const PTY_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

    /// How long to sleep between polls, so waiting does not spin a core.
    const POLL_STEP: std::time::Duration = std::time::Duration::from_millis(20);

    /// A terminal over `cat`, which stays quiet on its own so a test can feed it
    /// the bytes a program would have written.
    fn quiet_pane() -> Terminal {
        Terminal::with_command(20, 4, CommandBuilder::new("cat"), MAX_SCROLLBACK)
            .expect("test pane spawn")
    }

    fn feed(terminal: &mut Terminal, bytes: &[u8]) {
        terminal.feed_bytes(bytes);
    }

    #[test]
    fn test_a_panic_reading_output_resets_the_parse_and_is_kept_for_the_window_to_tell() {
        let mut terminal = quiet_pane();
        feed(&mut terminal, b"before ");
        terminal.guard_feed(|terminal| {
            terminal.feed_bytes(b"\x1b[3");
            panic!("parser gone wrong");
        });
        let failure = terminal.take_failure().expect("the failure is kept");
        assert!(failure.contains("parser gone wrong"), "{failure}");
        assert!(
            failure.contains("mod.rs:"),
            "and where it was raised: {failure}"
        );
        assert_eq!(terminal.take_failure(), None, "told once");

        // Reset, the half-read `ESC [3` is gone: what follows is text, not
        // the end of a color change.
        feed(&mut terminal, b"1mX");
        assert!(
            terminal.grid().to_text().contains("before 1mX"),
            "{}",
            terminal.grid().to_text()
        );
    }

    #[test]
    fn test_a_synchronized_frame_is_shown_whole_when_it_ends_not_while_it_is_drawn() {
        let mut terminal = quiet_pane();
        feed(&mut terminal, b"old prompt");

        // The frame clears the screen and starts redrawing it.
        feed(&mut terminal, b"\x1b[?2026h\x1b[2J\x1b[Hnew");
        assert!(
            terminal.grid().to_text().contains("old prompt"),
            "the half drawn frame is not shown"
        );
        assert!(!terminal.grid().to_text().contains("new"));

        feed(&mut terminal, b" frame\x1b[?2026l");
        let text = terminal.grid().to_text();
        assert!(
            text.contains("new frame"),
            "the finished frame shows: {text}"
        );
        assert!(!text.contains("old prompt"));
        assert!(!terminal.grid().synchronized_output());
    }

    #[test]
    fn test_two_frames_in_one_read_are_each_applied_in_order() {
        let mut terminal = quiet_pane();

        feed(
            &mut terminal,
            b"\x1b[?2026h\x1b[Hone\x1b[?2026l\x1b[?2026h\x1b[2J\x1b[Htwo\x1b[?2026l",
        );

        let text = terminal.grid().to_text();
        assert!(text.contains("two") && !text.contains("one"), "got: {text}");
        assert!(terminal.sync_hold.is_none());
    }

    #[test]
    fn test_frames_begun_inside_a_held_frame_are_released_in_one_pass() {
        // Regression: releasing a hold replayed it byte by byte, and every
        // start of a frame inside it held the rest again and replayed it once
        // more, by recursion: quadratic work and a stack as deep as the
        // number of starts.
        let mut terminal = quiet_pane();
        let mut stream = SYNC_OUTPUT_START.repeat(200_000);
        stream.extend_from_slice(b"drawn");
        stream.extend_from_slice(SYNC_OUTPUT_END);
        stream.extend_from_slice(b" after");
        let began = Instant::now();
        feed(&mut terminal, &stream);
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        assert!(terminal.grid().to_text().contains("drawn after"));
        assert!(terminal.sync_hold.is_none());
        assert!(!terminal.grid().synchronized_output());
    }

    #[test]
    fn test_a_frame_begun_and_drawn_in_one_read_is_still_held() {
        let mut terminal = quiet_pane();
        feed(&mut terminal, b"old\x1b[?2026h\x1b[2Jnew");
        assert!(terminal.grid().to_text().contains("old"));
        assert!(!terminal.grid().to_text().contains("new"));
    }

    #[test]
    fn test_a_kitty_delete_reserves_no_rows_and_a_query_is_answered() {
        // Regression: `a=d` became an empty image block and line-fed a band
        // of blank rows into the grid.
        let mut terminal = quiet_pane();
        feed(&mut terminal, b"\x1b_Ga=d\x1b\\");
        assert_eq!(terminal.grid().cursor(), (0, 0));
        feed(&mut terminal, b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
        assert_eq!(terminal.grid().cursor(), (0, 0));
        assert_eq!(
            terminal.combined.take_pending_responses(),
            b"\x1b_Gi=31;OK\x1b\\".to_vec()
        );
    }

    #[test]
    fn test_a_frame_that_never_ends_is_shown_after_the_timeout() {
        let mut terminal = quiet_pane();
        feed(&mut terminal, b"\x1b[?2026hstuck");
        assert!(!terminal.grid().to_text().contains("stuck"));

        terminal.sync_hold.as_mut().expect("held").since -= SYNC_OUTPUT_TIMEOUT;
        let drained = terminal.drain_output();

        assert!(drained, "draining a timed-out frame must report new output");
        assert!(terminal.grid().to_text().contains("stuck"));
        assert!(terminal.sync_hold.is_none());
        assert_eq!(terminal.sync_hold_deadline(), None);
    }

    #[test]
    fn test_pane_echo() {
        let mut terminal =
            Terminal::with_command(40, 10, CommandBuilder::new("bash"), MAX_SCROLLBACK)
                .expect("test pane spawn");
        terminal.write(b"echo hello\n");
        // Polled rather than slept through once: a shell on a loaded machine
        // takes far longer than any fixed beat to hand its output back.
        let deadline = std::time::Instant::now() + PTY_WAIT;
        let mut text = String::new();
        while std::time::Instant::now() < deadline {
            terminal.drain_output();
            text = terminal.grid().to_text();
            if text.contains("hello") {
                break;
            }
            thread::sleep(POLL_STEP);
        }
        assert!(
            text.contains("hello"),
            "expected 'hello' in output, got: {text}"
        );
    }

    #[test]
    fn test_a_running_command_works_only_while_it_prints() {
        // An agent waiting at its own prompt is a command still running, but
        // no work: once it stops printing it reads as idle, and an escape that
        // only moves the cursor or sets a title does not wake it.
        let mut terminal = Terminal::with_command(
            40,
            10,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("test pane spawn");
        let start = Instant::now();
        terminal.feed_program_output(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\agent\x1b]133;C\x1b\\");
        terminal.note_printing(start);
        assert!(terminal.command_running());
        assert!(terminal.working(start), "it printed just now");
        let quiet = start + WORKING_FOR;
        assert!(
            !terminal.working(quiet),
            "quiet since: waiting, not working"
        );
        terminal.feed_program_output(b"\x1b[3;4H\x1b]0;title\x07");
        terminal.note_printing(quiet);
        assert!(!terminal.working(quiet), "no text printed, so still idle");
        terminal.feed_program_output(b"thinking");
        terminal.note_printing(quiet);
        assert!(terminal.working(quiet), "printing again is working again");
    }

    #[test]
    fn test_shell_integration_marks_drive_prompt_state_and_line_start() {
        // A shell emitting OSC 133: the terminal's prompt state follows the marks
        // rather than the alt-screen heuristic, and the B mark records where
        // the editable command line begins.
        let mut terminal = Terminal::with_command(
            40,
            10,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("test pane spawn");
        assert!(
            terminal.is_at_prompt(),
            "no marks yet: primary-screen heuristic applies"
        );
        assert_eq!(terminal.prompt_line_start(), None);

        terminal.feed_program_output(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\");
        assert!(
            terminal.is_at_prompt(),
            "shell is drawing/accepting its prompt"
        );
        assert_eq!(
            terminal.prompt_line_start(),
            Some(2),
            "command text starts after \"$ \""
        );

        // The C mark means a command owns the terminal even though it never
        // entered the alt screen - a REPL or agent CLI on the primary screen.
        terminal.feed_program_output(b"ls\x1b]133;C\x1b\\");
        assert!(!terminal.is_at_prompt());
        // Still mid-command: the D mark ends it, and the next A starts a
        // fresh prompt whose line-start boundary is unknown until its B.
        terminal.feed_program_output(b"out\r\n\x1b]133;D;0\x1b\\\r\n");
        assert!(!terminal.is_at_prompt(), "between D and the next prompt");
        terminal.feed_program_output(b"\x1b]133;A\x1b\\");
        assert!(terminal.is_at_prompt());
        assert_eq!(
            terminal.prompt_line_start(),
            None,
            "A clears the stale boundary"
        );
        terminal.feed_program_output(b"$ \x1b]133;B\x1b\\");
        assert_eq!(terminal.prompt_line_start(), Some(2));
    }

    /// A terminal running `cat`, for feeding program output by hand.
    fn cat_terminal(cols: usize, rows: usize) -> Terminal {
        Terminal::with_command(
            cols,
            rows,
            winter_pty::CommandBuilder::new("cat"),
            winter_emulator::MAX_SCROLLBACK,
        )
        .expect("test pane spawn")
    }

    /// One finished command, `ls` printing `output`, then a fresh prompt.
    fn command_block(output: &str) -> Vec<u8> {
        format!(
            "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\x1b]133;C\x1b\\\r\n{output}\r\n\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\$ "
        )
        .into_bytes()
    }

    #[test]
    fn test_each_block_starts_on_the_row_its_prompt_began() {
        // Regression: block positions were estimated from the blocks' text
        // and compared against a scroll offset counted from the other end,
        // so "the block in view" was usually the wrong one.
        let mut terminal = cat_terminal(40, 6);
        terminal.feed_program_output(&command_block("out1\r\nout2"));
        assert_eq!(
            terminal.block_rows(),
            [0, 3],
            "$ ls, out1, out2, then the prompt"
        );
    }

    #[test]
    fn test_a_clear_pulls_earlier_block_starts_up_to_the_new_prompt() {
        let mut terminal = cat_terminal(40, 6);
        terminal.feed_program_output(&command_block("out"));
        terminal.feed_program_output(b"\x1b[H\x1b[2J\x1b]133;A\x1b\\");
        let rows = terminal.block_rows();
        let prompt = terminal.grid().absolute_cursor_row();
        assert_eq!(rows.last(), Some(&prompt));
        assert!(rows.windows(2).all(|pair| pair[0] <= pair[1]), "{rows:?}");
    }

    #[test]
    fn test_block_starts_follow_a_history_rebuild() {
        let mut terminal = cat_terminal(20, 2);
        terminal.grid_mut().set_word_wrap(true);
        terminal.feed_program_output(&command_block("abcdef ghijklm nopq"));
        terminal.feed_program_output(b"\r\n\r\n\r\n");
        terminal.resize(10, 2);
        assert!(terminal.settle_history(Instant::now() + Duration::from_secs(1)));
        let prompt = terminal.block_rows()[1];
        let cell = terminal.grid().absolute_cell(prompt, 0).map(|cell| cell.ch);
        assert_eq!(
            cell,
            Some('$'),
            "still the second prompt's row once its output folded"
        );
    }

    #[test]
    fn test_with_command_returns_an_error_instead_of_panicking_on_a_bad_command() {
        // Regression: PTY spawn failures used to be `.expect()`-ed, crashing
        // the whole app on an ordinary misconfiguration (a bad shell path,
        // fd exhaustion, ...). A nonexistent executable must surface as an
        // `Err`, not a panic, so callers can fall back or show an error.
        let result = Terminal::with_command(
            20,
            5,
            CommandBuilder::new("/nonexistent/winter-test-executable-xyz"),
            MAX_SCROLLBACK,
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_pane_resize_signals_pty() {
        let mut terminal =
            Terminal::with_command(20, 5, CommandBuilder::new("bash"), MAX_SCROLLBACK)
                .expect("test pane spawn");
        terminal.resize(40, 10);
        thread::sleep(std::time::Duration::from_millis(50));
        assert!(terminal.is_alive());
    }

    #[test]
    fn test_mux_pane_replays_scrollback_and_sends_input() {
        use std::io::{Read, Write};
        #[cfg(unix)]
        use std::os::unix::net::UnixListener;
        #[cfg(windows)]
        use uds_windows::UnixListener;
        use winter_mux::protocol::{self, ClientMessage};

        fn read_frame(conn: &mut impl Read) -> Vec<u8> {
            let mut len_bytes = [0u8; 4];
            conn.read_exact(&mut len_bytes).unwrap();
            let mut framed = len_bytes.to_vec();
            let mut body = vec![0u8; u32::from_be_bytes(len_bytes) as usize];
            conn.read_exact(&mut body).unwrap();
            framed.extend(body);
            framed
        }

        let path =
            std::env::temp_dir().join(format!("winter-mux-pane-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let socket_path = path.to_string_lossy().to_string();

        let (input_tx, input_rx) = mpsc::channel();
        let (resize_tx, resize_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _attach = read_frame(&mut conn); // client's Attach
            let session = "work";
            for frame in [
                protocol::encode(&ServerMessage::Attached {
                    session: session.into(),
                    cols: 80,
                    rows: 24,
                    pid: None,
                }),
                protocol::encode(&ServerMessage::Scrollback {
                    session: session.into(),
                    bytes: b"replayed\n".to_vec(),
                }),
                protocol::encode(&ServerMessage::Output {
                    session: session.into(),
                    bytes: b"live\n".to_vec(),
                }),
            ] {
                conn.write_all(&frame).unwrap();
            }
            // The terminal sends a Resize for its real geometry right after
            // attach, then whatever the user types; wait for the Input.
            let mut saw_matching_resize = false;
            loop {
                let frame = read_frame(&mut conn);
                let Some(msg) = protocol::decode::<ClientMessage>(&frame) else {
                    continue;
                };
                match msg {
                    ClientMessage::Input { bytes, .. } => {
                        let _ = input_tx.send(bytes);
                        break;
                    }
                    ClientMessage::Resize {
                        cols: 40, rows: 10, ..
                    } => saw_matching_resize = true,
                    _ => {}
                }
            }
            let _ = resize_tx.send(saw_matching_resize);
        });

        let mut terminal =
            Terminal::new_mux_at(&socket_path, 40, 10, "work", MAX_SCROLLBACK).unwrap();
        assert_eq!(terminal.mux_session(), Some("work"));

        let deadline = std::time::Instant::now() + PTY_WAIT;
        let mut text = String::new();
        while std::time::Instant::now() < deadline {
            terminal.drain_output();
            text = terminal.grid().to_text();
            if text.contains("replayed") && text.contains("live") {
                break;
            }
            thread::sleep(POLL_STEP);
        }
        assert!(
            text.contains("replayed"),
            "scrollback must replay, got: {text}"
        );
        assert!(
            text.contains("live"),
            "live output must render, got: {text}"
        );
        assert!(terminal.is_alive());

        terminal.write(b"echo hi\n");
        let sent = input_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(sent, b"echo hi\n");
        assert!(
            resize_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap(),
            "attach must tell the server the pane's real geometry"
        );
        let _ = server.join();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_mux_session_geometry_snaps_the_grid() {
        // The server owns the session's real geometry (the smallest among
        // attached clients). A terminal whose layout is larger must follow it,
        // letterboxing within the layout: instead of rendering a stream
        // wrapped for a width it doesn't have.
        use std::io::{Read, Write};
        #[cfg(unix)]
        use std::os::unix::net::UnixListener;
        #[cfg(windows)]
        use uds_windows::UnixListener;
        use winter_mux::protocol;

        fn read_frame(conn: &mut impl Read) -> Vec<u8> {
            let mut len_bytes = [0u8; 4];
            conn.read_exact(&mut len_bytes).unwrap();
            let mut framed = len_bytes.to_vec();
            let mut body = vec![0u8; u32::from_be_bytes(len_bytes) as usize];
            conn.read_exact(&mut body).unwrap();
            framed.extend(body);
            framed
        }

        let path =
            std::env::temp_dir().join(format!("winter-mux-geo-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let socket_path = path.to_string_lossy().to_string();

        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _attach = read_frame(&mut conn); // the pane's Attach
            for frame in [
                protocol::encode(&ServerMessage::Attached {
                    session: "s".into(),
                    cols: 20,
                    rows: 5,
                    pid: Some(std::process::id()),
                }),
                protocol::encode(&ServerMessage::Output {
                    session: "s".into(),
                    bytes: b"hello\n".to_vec(),
                }),
            ] {
                conn.write_all(&frame).unwrap();
            }
            let _resize = read_frame(&mut conn); // the attach-time Resize
            // Then the arbitration result: another client's smaller
            // geometry won.
            conn.write_all(&protocol::encode(&ServerMessage::Resized {
                session: "s".into(),
                cols: 10,
                rows: 3,
            }))
            .unwrap();
            // Hold the connection open until the terminal has drained.
            thread::sleep(std::time::Duration::from_millis(300));
        });

        let mut terminal = Terminal::new_mux_at(&socket_path, 30, 10, "s", MAX_SCROLLBACK).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            terminal.drain_output();
            if (terminal.grid().cols(), terminal.grid().rows()) == (10, 3) {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            (terminal.grid().cols(), terminal.grid().rows()),
            (10, 3),
            "the grid must follow the server-arbitrated session geometry"
        );
        assert!(terminal.grid().to_text().contains("hello"));
        // A server on this machine says which process the session runs, so
        // it is read here as a terminal's own child is, and its writes wake
        // the window: nothing need read it on a timer.
        assert_eq!(terminal.child_pid(), Some(std::process::id()));
        #[cfg(unix)]
        assert!(!terminal.polls_for_output());
        #[cfg(target_os = "linux")]
        assert_eq!(
            terminal.cwd().map(std::path::PathBuf::from),
            std::env::current_dir().ok()
        );

        let _ = server.join();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_new_mux_reports_missing_server() {
        assert!(
            Terminal::new_mux_at(
                "/tmp/winter-mux-pane-missing-test.sock",
                20,
                5,
                "s",
                MAX_SCROLLBACK
            )
            .is_err()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_has_foreground_process_detects_a_running_foreground_command() {
        // Regression: Escape in Insert mode should only be forwarded to a
        // running foreground command instead of switching straight to Normal
        // mode, so `has_foreground_process` must actually track a command
        // that isn't a full-screen (alt-screen) app.
        //
        // The prompt is waited for, and the command outlasts every wait, so
        // a machine too busy to start `bash` at once changes nothing.
        let mut shell = CommandBuilder::new("bash");
        shell.args(["--norc", "--noprofile"]);
        shell.env("PS1", "ready>");
        let mut terminal =
            Terminal::with_command(40, 10, shell, MAX_SCROLLBACK).expect("test pane spawn");
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        let wait_until = |terminal: &mut Terminal, done: &dyn Fn(&Terminal) -> bool| {
            while Instant::now() < deadline {
                terminal.drain_output();
                if done(terminal) {
                    return true;
                }
                thread::sleep(std::time::Duration::from_millis(20));
            }
            false
        };
        assert!(wait_until(&mut terminal, &|it| it
            .grid()
            .to_text()
            .contains("ready>")));
        wait_until(&mut terminal, &|it| !it.has_foreground_process());
        assert!(
            !terminal.has_foreground_process(),
            "an idle shell prompt has no foreground process"
        );

        terminal.write(b"sleep 60\n");
        let detected = wait_until(&mut terminal, &|it| it.has_foreground_process());
        assert!(
            detected,
            "a running `sleep` should count as a foreground process"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_keys_read_unechoed_are_a_password_only_with_sudo_in_front() {
        // The terminal as `sudo` 1.9 sets it for a password, which Python's
        // REPL sets too: a stand-in named `sudo` asks, one named otherwise not.
        let dir = std::env::temp_dir().join(format!("winter-password-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let waits_for = |name: &str| {
            let path = dir.join(name);
            std::fs::write(
                &path,
                "#!/bin/sh\nstty -echo -icanon -iexten isig\nsleep 5\n",
            )
            .expect("written");
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(&path, mode).expect("made runnable");
            let mut terminal = Terminal::with_command(40, 10, CommandBuilder::new("sh"), 100)
                .expect("test pane spawn");
            terminal.write(format!("{}\n", path.display()).as_bytes());
            let mut hidden = false;
            for _ in 0..150 {
                terminal.drain_output();
                hidden = matches!(
                    &terminal.transport,
                    TerminalTransport::Local { master, .. } if master.hidden_input().is_some()
                );
                if hidden && terminal.foreground_process_name().is_some() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(hidden, "{name} turned echo off");
            terminal.is_waiting_for_password()
        };
        assert!(waits_for("sudo"), "sudo asks for a password");
        let repl = waits_for("python3");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!repl, "a REPL set the same way does not");
    }

    #[test]
    fn test_is_line_rewrite_pending_detects_carriage_return_and_erasure() {
        assert!(is_line_rewrite_pending(b"line\r"));
        assert!(!is_line_rewrite_pending(b"line\r\n"));
        assert!(!is_line_rewrite_pending(b"line\n"));
        assert!(is_line_rewrite_pending(b"line\x1b[2K"));
        assert!(is_line_rewrite_pending(b"line\x1b[K"));
        assert!(is_line_rewrite_pending(b"line\x1b[0K"));
        assert!(is_line_rewrite_pending(b"line\x1b[G"));
        assert!(is_line_rewrite_pending(b"line\x1b[1G"));
        assert!(is_line_rewrite_pending(b"line\x1b[0G"));
        assert!(is_line_rewrite_pending(b"line\x1b[?25l"));
        assert!(is_line_rewrite_pending(b"line\x1b"));
        assert!(is_line_rewrite_pending(b"line\x1b["));
        assert!(is_line_rewrite_pending(b"line\x1b[?"));
        assert!(!is_line_rewrite_pending(b"regular line text"));
        assert!(!is_line_rewrite_pending(b""));
    }

    #[test]
    fn test_chunks_need_coalescing_inspects_across_chunk_boundaries() {
        let single_cr = vec![b"Running command...\r".to_vec()];
        assert!(chunks_need_coalescing(&single_cr));

        let completed_line = vec![b"Running command...\r\n".to_vec()];
        assert!(!chunks_need_coalescing(&completed_line));

        let split_erase = vec![b"old progress \r\x1b[".to_vec(), b"2K".to_vec()];
        assert!(chunks_need_coalescing(&split_erase));

        let text_after_cr = vec![
            b"old progress\r\x1b[2K".to_vec(),
            b"new progress text".to_vec(),
        ];
        assert!(!chunks_need_coalescing(&text_after_cr));
    }

    #[test]
    fn test_a_large_paste_into_a_program_not_reading_does_not_block() {
        // `sleep` never reads its input: the kernel's buffer fills after a
        // few KiB, and a write on the caller's thread would wait for it.
        let mut sleep = winter_pty::CommandBuilder::new("sleep");
        sleep.arg("30");
        let mut terminal = Terminal::with_command(20, 5, sleep, 100).expect("spawn");
        let started = Instant::now();
        terminal.write(&vec![b'a'; 1 << 20]);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "returned in {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn test_a_drain_stops_at_its_budget_and_leaves_the_rest_queued() {
        let (tx, rx) = mpsc::sync_channel(PTY_QUEUE_CHUNKS);
        for _ in 0..3 {
            tx.send(vec![b'y'; 300 * 1024]).expect("queued");
        }
        let mut chunks = Vec::new();
        let mut budget = MAX_DRAIN_BYTES;
        take_queued(&rx, &mut chunks, &mut budget);
        assert_eq!(chunks.len(), 2, "the second chunk spends the budget");
        assert_eq!(budget, 0);
        assert!(rx.try_recv().is_ok(), "the third waits for the next pass");
    }

    #[cfg(unix)]
    #[test]
    fn test_closing_a_pane_does_not_wait_for_its_program_to_end() {
        // A program that ignores SIGHUP is the slow case: the kill waits out
        // a grace period before SIGKILL, which closing used to do on the UI
        // thread.
        let dir = std::env::temp_dir().join(format!("winter-reap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let pid_file = dir.join("pid");
        let mut command = winter_pty::CommandBuilder::new("sh");
        command.args([
            "-c",
            &format!(
                "trap '' HUP; echo $$ > {}; exec sleep 30",
                pid_file.display()
            ),
        ]);
        let terminal = Terminal::with_command(20, 5, command, 100).expect("spawn");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pid_file.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        let pid = std::fs::read_to_string(&pid_file).expect("pid");
        let started = Instant::now();
        drop(terminal);
        assert!(
            started.elapsed() < Duration::from_millis(40),
            "{:?}",
            started.elapsed()
        );
        let alive = || {
            std::process::Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|status| status.success())
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(), "the program was still ended");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

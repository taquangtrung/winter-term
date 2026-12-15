//! Winter's pseudo-terminals: a terminal for a program to run in, and the
//! program started in it. [`native_pty_system`] opens one ([`PtySystem::openpty`]),
//! giving the end Winter keeps ([`MasterPty`]: what the program prints, what
//! is typed to it, its size) and the end the program runs on ([`SlavePty`]),
//! which starts it from a [`CommandBuilder`] as a [`Child`].
//!
//! - `command`: the program to start, its arguments, its environment, and
//!   where it starts.
//! - [`unix`]: Unix's terminals, and taking one over across `exec` so a
//!   window can replace its own binary while its programs go on running.
//! - `windows`: Windows' pseudo console (ConPTY).

mod command;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
mod windows;

use std::fmt;
use std::io::{self, Read, Write};

pub use command::CommandBuilder;

// ========================================================================
// Constants
// ========================================================================

/// The rows and columns of a terminal no one has sized yet.
const DEFAULT_ROWS: u16 = 24;
const DEFAULT_COLS: u16 = 80;

// ========================================================================
// Data Structures
// ========================================================================

/// How big a terminal is: its rows and columns of cells, and the pixels
/// they take where the program asks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PtySize {
    /// How many columns of cells it has.
    pub cols: u16,
    /// How many pixels tall it is, or 0 where no one says.
    pub pixel_height: u16,
    /// How many pixels wide it is, or 0 where no one says.
    pub pixel_width: u16,
    /// How many rows of cells it has.
    pub rows: u16,
}

/// The two ends of a terminal just opened.
pub struct PtyPair {
    /// The end Winter keeps: what the program prints, what is typed to it.
    pub master: Box<dyn MasterPty + Send>,
    /// The end the program runs on; dropped once the program has started.
    pub slave: Box<dyn SlavePty + Send>,
}

/// How a program ended: its exit code, and on Unix the signal that ended
/// it, if one did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExitStatus {
    /// Its exit code: 1 for one a signal ended.
    code: u32,
    /// The name of the signal that ended it, if one did.
    signal: Option<String>,
}

/// The terminals of the system Winter runs on.
#[derive(Clone, Copy, Debug, Default)]
pub struct NativePtySystem;

/// How a terminal reads what is typed while it does not echo it, as a
/// password is read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HiddenInput {
    /// A key at a time, as `sudo` reads a password, and as some line
    /// editors (Python's REPL) read anything: a password only when the
    /// program in front is known to ask for one.
    Keys,
    /// A line at a time, as `su`, `passwd`, `ssh`, and `read -s` read a
    /// password: only a password is read so.
    Lines,
}

// ========================================================================
// Traits
// ========================================================================

/// The end of a terminal Winter keeps.
pub trait MasterPty: Send {
    /// Tell the terminal, and so its program, its new `size`.
    fn resize(&self, size: PtySize) -> anyhow::Result<()>;

    /// What the program prints, read from a handle of its own: read on a
    /// thread, it ends once the program and all it started have closed the
    /// terminal.
    fn try_clone_reader(&self) -> anyhow::Result<Box<dyn Read + Send>>;

    /// Where what is typed to the program goes. There is one writer; asking
    /// again is an error.
    fn take_writer(&self) -> anyhow::Result<Box<dyn Write + Send>>;

    /// The terminal's descriptor, to ask the system about it (the program in
    /// its foreground) or to hand it over across `exec`.
    #[cfg(unix)]
    fn as_raw_fd(&self) -> Option<std::os::fd::RawFd>;

    /// How the terminal reads what is typed while it does not echo it, as
    /// for a password; `None` while it echoes, or reads keys as a shell's
    /// line editor or a full-screen program does.
    fn hidden_input(&self) -> Option<HiddenInput> {
        None
    }
}

/// The end of a terminal a program runs on.
pub trait SlavePty {
    /// Start `command` on this terminal.
    fn spawn_command(
        &self,
        command: CommandBuilder,
    ) -> anyhow::Result<Box<dyn Child + Send + Sync>>;
}

/// What can end a program, kept apart from the program itself so one thread
/// can end it while another waits for it.
pub trait ChildKiller: fmt::Debug + Send {
    /// End the program: on Unix first asked to with `SIGHUP`, as a terminal
    /// closing would.
    fn kill(&mut self) -> io::Result<()>;

    /// Another of these for the same program.
    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync>;
}

/// A program started on a terminal.
pub trait Child: fmt::Debug + ChildKiller + Send {
    /// How it ended, or `None` while it runs.
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    /// Wait for it to end, and how it did.
    fn wait(&mut self) -> io::Result<ExitStatus>;

    /// Its process id, where it has one.
    fn process_id(&self) -> Option<u32>;
}

/// Where terminals come from.
pub trait PtySystem {
    /// Open a terminal of `size`.
    fn openpty(&self, size: PtySize) -> anyhow::Result<PtyPair>;
}

// ========================================================================
// PtySize
// ========================================================================

impl Default for PtySize {
    fn default() -> Self {
        Self {
            cols: DEFAULT_COLS,
            pixel_height: 0,
            pixel_width: 0,
            rows: DEFAULT_ROWS,
        }
    }
}

// ========================================================================
// ExitStatus
// ========================================================================

impl ExitStatus {
    /// A program that exited with `code`.
    pub fn with_exit_code(code: u32) -> Self {
        Self { code, signal: None }
    }

    /// A program the signal called `signal` ended.
    pub fn with_signal(signal: &str) -> Self {
        Self {
            code: 1,
            signal: Some(signal.to_string()),
        }
    }

    /// Whether it ended well: exit code 0, and no signal.
    pub fn success(&self) -> bool {
        self.signal.is_none() && self.code == 0
    }

    /// Its exit code.
    pub fn exit_code(&self) -> u32 {
        self.code
    }

    /// The name of the signal that ended it, if one did.
    pub fn signal(&self) -> Option<&str> {
        self.signal.as_deref()
    }
}

impl From<std::process::ExitStatus> for ExitStatus {
    fn from(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                return Self::with_signal(&unix::signal_name(signal));
            }
        }
        let code = status
            .code()
            .map_or_else(|| u32::from(!status.success()), |code| code as u32);
        Self::with_exit_code(code)
    }
}

impl fmt::Display for ExitStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.signal {
            Some(signal) => write!(f, "ended by {signal}"),
            None => write!(f, "exited with code {}", self.code),
        }
    }
}

// ========================================================================
// NativePtySystem
// ========================================================================

impl PtySystem for NativePtySystem {
    fn openpty(&self, size: PtySize) -> anyhow::Result<PtyPair> {
        #[cfg(unix)]
        {
            unix::openpty(size)
        }
        #[cfg(windows)]
        {
            windows::openpty(size)
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The terminals of the system Winter runs on.
pub fn native_pty_system() -> Box<dyn PtySystem + Send> {
    Box::new(NativePtySystem)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_an_exit_is_good_only_with_code_zero_and_no_signal() {
        assert!(ExitStatus::with_exit_code(0).success());
        assert!(!ExitStatus::with_exit_code(2).success());
        let hung_up = ExitStatus::with_signal("Hangup");
        assert!(!hung_up.success());
        assert_eq!(hung_up.signal(), Some("Hangup"));
    }
}

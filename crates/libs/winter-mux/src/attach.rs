//! Attaching to a session from a terminal, as `winter mux attach` does in
//! one: the terminal in raw mode, every key handed to the session as it is
//! typed, the session's output drawn as it comes, and the terminal's size
//! reported whenever it changes, so a full-screen program (an editor, a
//! pager, an agent) runs through it as in a tab. `C-\` detaches, leaving
//! the session running, as dtach's does.

use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use winter_base::tty::{self, RawMode};

use crate::protocol::{CellPixels, ClientMessage, Geometry, ServerMessage};
use crate::transport::MuxTransport;

// ========================================================================
// Constants
// ========================================================================

/// The key that detaches: `C-\`, as dtach takes it.
pub const DETACH_KEY: u8 = 0x1c;

/// How long the loop rests between looks at the server while output, keys,
/// or a resize came lately: short enough that a program's answer to what
/// was typed shows at once.
const BUSY_WAIT: Duration = Duration::from_millis(5);

/// How long it rests once quiet for [`QUIET_AFTER`]: a key ends the rest at
/// once, so only output that starts by itself waits up to this long.
const IDLE_WAIT: Duration = Duration::from_millis(50);

/// How long without output, keys, or a resize the session counts as quiet.
const QUIET_AFTER: Duration = Duration::from_secs(1);

/// How much one read of the keyboard takes at most.
const READ_CHUNK: usize = 4096;

/// What leaves the modes the session's program may have set on the
/// terminal (the alternate screen, mouse reporting, bracketed paste, focus
/// events, a hidden cursor, colors), so the shell it detaches to is as it
/// was.
const RESET_MODES: &[u8] =
    b"\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[0m";

// ========================================================================
// Data Structures
// ========================================================================

/// How an attach ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ended {
    /// The connection to the server closed.
    Closed,
    /// The user detached; the session runs on.
    Detached,
    /// The session's program exited, with its status unless it was
    /// signalled.
    Exited(Option<i32>),
}

// ========================================================================
// Functions
// ========================================================================

/// Runs `session`, already attached on `client`, in this process's
/// terminal until the user detaches (`C-\`), the program exits, or the
/// connection closes. The terminal is put back as it was before this
/// returns; an error from the server is written to standard error.
pub fn attach_terminal(client: &mut impl MuxTransport, session: &str) -> anyhow::Result<Ended> {
    let raw = RawMode::enter()?;
    tty::watch_resizes()?;
    let ended = run(client, session);
    drop(raw);
    let mut stdout = io::stdout();
    stdout.write_all(RESET_MODES)?;
    stdout.flush()?;
    ended
}

/// The loop [`attach_terminal`] runs with the terminal in raw mode.
fn run(client: &mut impl MuxTransport, session: &str) -> anyhow::Result<Ended> {
    report_size(client, session)?;
    let keys = read_keys();
    let mut stdout = io::stdout().lock();
    // A key that ended a rest, sent before any typed after it.
    let mut held: Option<Vec<u8>> = None;
    let mut last_busy = Instant::now();
    loop {
        let mut busy = false;
        while let Some(message) = client.recv()? {
            busy = true;
            match message {
                ServerMessage::Output { bytes, .. } | ServerMessage::Scrollback { bytes, .. } => {
                    stdout.write_all(&bytes)?;
                }
                ServerMessage::Exit { code, .. } => return Ok(Ended::Exited(code)),
                ServerMessage::Error { message } => eprint!("winter mux: {message}\r\n"),
                ServerMessage::AgentState { .. }
                | ServerMessage::Attached { .. }
                | ServerMessage::Hello { .. }
                | ServerMessage::Resized { .. }
                | ServerMessage::SessionList { .. } => {}
            }
        }
        stdout.flush()?;
        if client.eof() {
            return Ok(Ended::Closed);
        }
        loop {
            let typed = match held.take().map_or_else(|| keys.try_recv(), Ok) {
                Ok(typed) => typed,
                Err(TryRecvError::Empty) => break,
                // The keyboard closed: nothing more can be typed.
                Err(TryRecvError::Disconnected) => return detach(client),
            };
            busy = true;
            let (before, detaching) = before_detach(&typed);
            if !before.is_empty() {
                client.send_input(session, before)?;
            }
            if detaching {
                return detach(client);
            }
        }
        if tty::take_resized() {
            busy = true;
            report_size(client, session)?;
        }
        if busy {
            last_busy = Instant::now();
            continue;
        }
        // Rest until a key is typed or it is time to look at the server
        // again: never a busy loop, and a key is never kept waiting.
        match keys.recv_timeout(rest(last_busy.elapsed())) {
            Ok(typed) => held = Some(typed),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return detach(client),
        }
    }
}

/// How long to rest after `quiet` with nothing from the server, the
/// keyboard, or a resize.
fn rest(quiet: Duration) -> Duration {
    match quiet < QUIET_AFTER {
        true => BUSY_WAIT,
        false => IDLE_WAIT,
    }
}

/// Detaches `client`, leaving its session running.
fn detach(client: &mut impl MuxTransport) -> anyhow::Result<Ended> {
    client.send(&ClientMessage::Detach)?;
    Ok(Ended::Detached)
}

/// Tells the server the terminal's size, which it arbitrates with any
/// other client attached; nothing when the terminal will not say.
fn report_size(client: &mut impl MuxTransport, session: &str) -> anyhow::Result<()> {
    let Some(size) = tty::size() else {
        return Ok(());
    };
    let geometry = Geometry {
        cell_px: size
            .cell_px()
            .map(|(width, height)| CellPixels { height, width }),
        cols: size.cols,
        rows: size.rows,
    };
    client.resize(session, geometry)
}

/// What is typed, as it is read, from a thread of its own: the read
/// blocks, and the loop must go on drawing output meanwhile. The channel
/// closes when the keyboard does.
fn read_keys() -> Receiver<Vec<u8>> {
    let (send, keys) = mpsc::channel();
    thread::spawn(move || {
        let mut stdin = io::stdin();
        let mut chunk = [0u8; READ_CHUNK];
        loop {
            match stdin.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(read) => {
                    if send.send(chunk[..read].to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    keys
}

/// The bytes typed before the detach key, and whether it was typed: what
/// follows it is never sent.
fn before_detach(typed: &[u8]) -> (&[u8], bool) {
    match typed.iter().position(|byte| *byte == DETACH_KEY) {
        Some(at) => (&typed[..at], true),
        None => (typed, false),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_quiet_session_is_looked_at_ten_times_less_often() {
        assert_eq!(rest(Duration::ZERO), BUSY_WAIT, "busy: direct");
        // Before, an idle session was looked at 200 times a second.
        assert_eq!(rest(QUIET_AFTER), IDLE_WAIT, "quiet: rests longer");
        assert!(IDLE_WAIT >= BUSY_WAIT * 10);
    }

    #[test]
    fn test_what_is_typed_after_the_detach_key_is_never_sent() {
        assert_eq!(before_detach(b"ls\r"), (&b"ls\r"[..], false));
        assert_eq!(before_detach(b"ab\x1cxy"), (&b"ab"[..], true));
        assert_eq!(before_detach(b"\x1c"), (&b""[..], true));
    }
}

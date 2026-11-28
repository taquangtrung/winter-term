//! Waking the window when a connection to the mux server has output, so a
//! terminal attached to a session is read when its server writes rather
//! than on a timer: a thread waits on a second handle to the connection,
//! wakes the window once, and waits again only after the window has read
//! what was there, as a terminal's own pty reader does.

use std::io;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;

use winter_base::readable::{Readiness, wait_readable};

// ========================================================================
// Data Structures
// ========================================================================

/// The watch on one connection, ended when dropped.
pub(crate) struct ReadyWatch {
    shared: Arc<Shared>,
}

/// What the watching thread and the window share.
#[derive(Default)]
struct Shared {
    /// Set once the connection closed and the thread has ended.
    closed: AtomicBool,
    /// Signalled when [`Turn`] changes.
    changed: Condvar,
    turn: Mutex<Turn>,
}

/// Whose turn it is.
#[derive(Default)]
struct Turn {
    /// Whether the thread has woken the window for output it has yet to
    /// read.
    woken: bool,
    /// Whether the watch was dropped: the thread ends.
    stopped: bool,
}

// ========================================================================
// ReadyWatch Implementations
// ========================================================================

impl ReadyWatch {
    /// Watches `stream`, a second handle on a client's connection, waking
    /// the window whenever the server has written to it.
    pub(crate) fn spawn(stream: UnixStream) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let watched = Arc::clone(&shared);
        thread::Builder::new()
            .name("winter mux ready".into())
            .spawn(move || watch(&stream, &watched))?;
        Ok(Self { shared })
    }

    /// Whether the connection is still watched: not once it closed.
    pub(crate) fn is_watching(&self) -> bool {
        !self.shared.closed.load(Ordering::Acquire)
    }

    /// Says the window has read everything there was, so the next output
    /// wakes it again.
    pub(crate) fn drained(&self) {
        self.shared.lock().woken = false;
        self.shared.changed.notify_one();
    }
}

impl Drop for ReadyWatch {
    fn drop(&mut self) {
        self.shared.lock().stopped = true;
        self.shared.changed.notify_one();
    }
}

// ========================================================================
// Shared Implementations
// ========================================================================

impl Shared {
    /// The turn, whatever a panicking holder left it as.
    fn lock(&self) -> std::sync::MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The watching thread: waits for `stream` to have something to read,
/// wakes the window, and waits for the window to read it, until the
/// connection closes or the watch is dropped.
fn watch(stream: &UnixStream, shared: &Shared) {
    loop {
        let closed = !matches!(wait_readable(stream.as_fd()), Ok(Readiness::Readable));
        let mut turn = shared.lock();
        if turn.stopped {
            return;
        }
        turn.woken = true;
        winter_base::wake::wake_window();
        if closed {
            shared.closed.store(true, Ordering::Release);
            return;
        }
        while turn.woken && !turn.stopped {
            turn = shared
                .changed
                .wait(turn)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if turn.stopped {
            return;
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};

    use super::*;

    /// Waits up to a second for `done`.
    fn soon(done: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if done() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        done()
    }

    #[test]
    fn test_the_watch_waits_for_each_drain_and_ends_when_the_server_closes() {
        let (mut server, client) = UnixStream::pair().expect("a socket pair");
        let watch =
            ReadyWatch::spawn(client.try_clone().expect("a second handle")).expect("spawns");
        server.write_all(b"out").expect("written");
        assert!(soon(|| watch.shared.lock().woken), "woken by output");
        let mut read = [0u8; 3];
        (&client).read_exact(&mut read).expect("read");
        watch.drained();
        assert!(watch.is_watching());
        drop(server);
        assert!(soon(|| !watch.is_watching()), "the close ends the watch");
    }
}

//! Waiting, on a thread of its own, for a file descriptor to have
//! something to read: what lets a connection read on the window's thread
//! wake the window when data comes, rather than the window looking on a
//! timer.

use std::io;
use std::os::fd::{AsRawFd, BorrowedFd};

// ========================================================================
// Data Structures
// ========================================================================

/// What [`wait_readable`] found.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Readiness {
    /// The far end closed, or the descriptor failed: nothing more will
    /// come, though what came before it may still be read.
    Closed,
    /// There is something to read.
    Readable,
}

// ========================================================================
// Functions
// ========================================================================

/// Blocks until `fd` has something to read or is closed. A signal does
/// not end the wait.
#[allow(unsafe_code)]
pub fn wait_readable(fd: BorrowedFd<'_>) -> io::Result<Readiness> {
    let mut watched = libc::pollfd {
        events: libc::POLLIN,
        fd: fd.as_raw_fd(),
        revents: 0,
    };
    loop {
        // SAFETY: `watched` is one live `pollfd`, matching the count of 1,
        // and `fd` is borrowed open for the call.
        let ready = unsafe { libc::poll(&mut watched, 1, -1) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        let closed = libc::POLLHUP | libc::POLLERR | libc::POLLNVAL;
        return Ok(match watched.revents & closed {
            0 => Readiness::Readable,
            _ => Readiness::Closed,
        });
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;

    use super::*;

    #[test]
    fn test_a_socket_is_readable_once_written_to_and_closed_once_hung_up() {
        let (mut ours, theirs) = UnixStream::pair().expect("a socket pair");
        ours.write_all(b"x").expect("written");
        assert_eq!(
            wait_readable(theirs.as_fd()).expect("waits"),
            Readiness::Readable
        );
        ours.shutdown(std::net::Shutdown::Both).expect("hung up");
        drop(ours);
        let mut seen = [0u8; 1];
        let _ = std::io::Read::read(&mut &theirs, &mut seen);
        assert_eq!(
            wait_readable(theirs.as_fd()).expect("waits"),
            Readiness::Closed
        );
    }
}

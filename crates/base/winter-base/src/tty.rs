//! The terminal a command-line client runs in, for a client that hands
//! every key on as it is typed (`winter mux attach`): raw mode, undone when
//! the client is done, the terminal's size, and word of each resize.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

// ========================================================================
// Constants
// ========================================================================

/// Standard input's file descriptor, the terminal raw mode is set on.
const STDIN: libc::c_int = libc::STDIN_FILENO;

/// Standard output's file descriptor, the terminal the size is read from.
const STDOUT: libc::c_int = libc::STDOUT_FILENO;

/// Whether the terminal was resized since [`take_resized`] last said so,
/// set by the `SIGWINCH` handler [`watch_resizes`] installs.
static RESIZED: AtomicBool = AtomicBool::new(false);

// ========================================================================
// Data Structures
// ========================================================================

/// Raw mode on standard input, while this lives: every byte typed reaches
/// the reader at once, unechoed, the terminal's own keys (`C-c`, `C-z`,
/// line editing) left to the program at the far end. Dropped, the
/// terminal is as it was.
pub struct RawMode {
    /// The terminal's settings before raw mode, put back on drop.
    saved: libc::termios,
}

/// A terminal's size: its grid, and its whole area in pixels when the
/// terminal says.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TermSize {
    /// Column count.
    pub cols: u16,
    /// The area's height in pixels, or 0 when the terminal does not say.
    pub height_px: u16,
    /// Row count.
    pub rows: u16,
    /// The area's width in pixels, or 0 when the terminal does not say.
    pub width_px: u16,
}

// ========================================================================
// RawMode Implementations
// ========================================================================

impl RawMode {
    /// Puts standard input's terminal in raw mode until the guard drops.
    #[allow(unsafe_code)]
    pub fn enter() -> io::Result<Self> {
        // SAFETY: `termios` is plain data, so zeroed is a valid value for
        // `tcgetattr` to fill in; each call is handed a pointer to a local
        // that outlives it, and its result is checked.
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(STDIN, &mut saved) != 0 {
                return Err(io::Error::last_os_error());
            }
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            if libc::tcsetattr(STDIN, libc::TCSANOW, &raw) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { saved })
        }
    }
}

impl Drop for RawMode {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: `saved` is the settings `tcgetattr` read, alive for the
        // call. Output still queued is written first (`TCSADRAIN`).
        unsafe {
            libc::tcsetattr(STDIN, libc::TCSADRAIN, &self.saved);
        }
    }
}

// ========================================================================
// TermSize Implementations
// ========================================================================

impl TermSize {
    /// One cell's size in pixels, `(width, height)`, when the terminal
    /// gives its area in pixels.
    pub fn cell_px(self) -> Option<(u16, u16)> {
        let ok = self.cols > 0 && self.rows > 0 && self.width_px > 0 && self.height_px > 0;
        ok.then(|| (self.width_px / self.cols, self.height_px / self.rows))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The size of standard output's terminal; `None` when it is no terminal
/// or will not say.
#[allow(unsafe_code)]
pub fn size() -> Option<TermSize> {
    // SAFETY: `winsize` is plain data, so zeroed is a valid value for the
    // `TIOCGWINSZ` ioctl to fill in through a pointer to a live local.
    let size = unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        if libc::ioctl(STDOUT, libc::TIOCGWINSZ, &mut size) != 0 {
            return None;
        }
        size
    };
    (size.ws_col > 0 && size.ws_row > 0).then_some(TermSize {
        cols: size.ws_col,
        height_px: size.ws_ypixel,
        rows: size.ws_row,
        width_px: size.ws_xpixel,
    })
}

/// Has every resize of the terminal from now on noted, for
/// [`take_resized`] to say; reads in flight carry on through one.
#[allow(unsafe_code)]
pub fn watch_resizes() -> io::Result<()> {
    // SAFETY: `sigaction` is plain data, so zeroed is a valid start; the
    // handler only stores to an atomic, which is safe in a signal handler.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_resize as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGWINCH, &action, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Whether the terminal was resized since this last said so.
pub fn take_resized() -> bool {
    RESIZED.swap(false, Ordering::Relaxed)
}

/// The `SIGWINCH` handler: notes the resize, for [`take_resized`].
extern "C" fn on_resize(_signal: libc::c_int) {
    RESIZED.store(true, Ordering::Relaxed);
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_cell_s_size_is_the_area_over_the_grid_and_unknown_without_pixels() {
        let size = TermSize {
            cols: 80,
            height_px: 480,
            rows: 24,
            width_px: 640,
        };
        assert_eq!(size.cell_px(), Some((8, 20)));
        let unsaid = TermSize {
            height_px: 0,
            width_px: 0,
            ..size
        };
        assert_eq!(unsaid.cell_px(), None);
    }
}

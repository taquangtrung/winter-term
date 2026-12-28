//! Reads of the system that can hang, kept off the window's thread: a
//! process short of memory keeps whoever reads its command line waiting for
//! as long as it is, so each read runs on a worker and is waited for only
//! briefly. One that takes longer is picked up once it is done.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

// ========================================================================
// Constants
// ========================================================================

/// How long a read is waited for. It takes well under a millisecond as a
/// rule, so this is met only by one that hangs, and is short of a pause the
/// user feels.
const PATIENCE: Duration = Duration::from_millis(50);

// ========================================================================
// Data Structures
// ========================================================================

/// One thing read time after time, never twice at once: the read still
/// running, if the last took too long.
pub(super) struct Patient<T> {
    running: Option<mpsc::Receiver<T>>,
}

/// A read, as the worker takes it.
type Read = Box<dyn FnOnce() + Send>;

/// The worker reads run on, started by the first. One that hangs is left to
/// its read, and the next read starts another.
static WORKER: Mutex<Option<mpsc::Sender<Read>>> = Mutex::new(None);

// ========================================================================
// Patient Implementations
// ========================================================================

impl<T> Default for Patient<T> {
    fn default() -> Self {
        Self { running: None }
    }
}

impl<T: Send + 'static> Patient<T> {
    /// What `read` says, or what the read still running said, done since.
    /// `None` when neither is ready; the window is woken once it is.
    pub(super) fn ask(&mut self, read: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        self.ask_within(PATIENCE, read)
    }

    /// The same without waiting at all, for one whose last answer will do
    /// meanwhile: on a busy machine the worker is slow to get its turn, and
    /// waiting for it is felt in typing.
    pub(super) fn ask_ahead(&mut self, read: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        self.ask_within(Duration::ZERO, read)
    }

    fn ask_within(
        &mut self,
        patience: Duration,
        read: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        if self.running.is_some() {
            // One that ended without an answer is asked again next time.
            return self.take_late();
        }
        let (tx, rx) = mpsc::channel();
        let late = Arc::new(AtomicBool::new(false));
        let is_late = Arc::clone(&late);
        hand_to_worker(Box::new(move || {
            let sent = tx.send(read()).is_ok();
            if sent && is_late.load(Ordering::SeqCst) {
                winter_base::wake::wake_window();
            }
        }));
        match rx.recv_timeout(patience) {
            Ok(said) => Some(said),
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => {
                // One not waited for is no sign that the worker hangs.
                if !patience.is_zero() {
                    forget_worker();
                }
                late.store(true, Ordering::SeqCst);
                self.running = Some(rx);
                // Sent between the wait's end and the flag, it woke nothing.
                self.take_late()
            }
        }
    }

    /// Whether a read is still to be taken.
    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// What the read that took too long said, once it is done.
    pub(super) fn take_late(&mut self) -> Option<T> {
        match self.running.as_ref()?.try_recv() {
            Ok(said) => {
                self.running = None;
                Some(said)
            }
            Err(TryRecvError::Disconnected) => {
                self.running = None;
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Have the worker run `read`, starting one where there is none. Dropped,
/// and so answered as ended, when no thread can be started.
fn hand_to_worker(read: Read) {
    let mut worker = WORKER.lock().unwrap_or_else(PoisonError::into_inner);
    let read = match worker.as_ref() {
        Some(running) => match running.send(read) {
            Ok(()) => return,
            Err(mpsc::SendError(read)) => read,
        },
        None => read,
    };
    *worker = start_worker();
    if let Some(started) = worker.as_ref() {
        let _ = started.send(read);
    }
}

/// Leave the worker to the read it hangs on: it ends once that is done.
fn forget_worker() {
    WORKER.lock().unwrap_or_else(PoisonError::into_inner).take();
}

/// A thread running each read it is sent, in order.
fn start_worker() -> Option<mpsc::Sender<Read>> {
    let (tx, reads) = mpsc::channel::<Read>();
    thread::Builder::new()
        .name("winter processes".into())
        .spawn(move || reads.into_iter().for_each(|read| read()))
        .ok()
        .map(|_| tx)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Long enough for a thread to be scheduled on a loaded machine.
    const LONG: Duration = Duration::from_secs(10);

    /// Regression: with many agents printing, the window waited for the
    /// worker at each output, and typing lagged.
    #[test]
    fn test_a_read_asked_ahead_is_not_waited_for() {
        let (release, held) = mpsc::channel::<()>();
        let mut patient = Patient::default();
        let said = patient.ask_ahead(move || held.recv().is_ok());
        assert_eq!(said, None, "it returned with the read still held");
        release.send(()).expect("the read still runs");
        let end = Instant::now() + LONG;
        let mut late = None;
        while late.is_none() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
            late = patient.take_late();
        }
        assert_eq!(late, Some(true));
    }

    /// Regression: a process whose command line would not read froze the
    /// window for as long as it hung.
    #[test]
    fn test_a_read_that_hangs_is_left_behind_and_picked_up_once_done() {
        let (release, held) = mpsc::channel::<()>();
        let mut patient = Patient::default();
        let asked = Instant::now();
        let hung = patient.ask(move || {
            let _ = held.recv();
            1
        });
        assert_eq!(hung, None);
        assert!(asked.elapsed() < LONG, "it was not waited out");
        assert_eq!(patient.ask(|| 2), None, "never two at once");

        let other = (0..100).find_map(|_| Patient::default().ask(|| 3));
        assert_eq!(other, Some(3), "other reads go on meanwhile");

        release.send(()).expect("the read still runs");
        let end = Instant::now() + LONG;
        let mut late = None;
        while late.is_none() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
            late = patient.take_late();
        }
        assert_eq!(late, Some(1));
    }
}

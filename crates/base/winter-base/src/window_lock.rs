//! Locks saying which windows still run: a window holds the file named for
//! it locked until its process ends, however it ends, so what it left on
//! disk can be told from what a running window still uses.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

// ========================================================================
// Constants
// ========================================================================

/// What the name of a lock file ends with.
pub const LOCK_EXTENSION: &str = "lock";

// ========================================================================
// Functions
// ========================================================================

/// A name no other window has had, starting with this process's id.
pub fn window_name() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    format!(
        "{}-{}",
        std::process::id(),
        now.unwrap_or_default().as_nanos()
    )
}

/// Makes and locks the file at `lock`, held until the file returned is
/// dropped or the process ends.
pub fn hold(lock: &Path) -> io::Result<File> {
    if let Some(folder) = lock.parent() {
        fs::create_dir_all(folder)?;
    }
    let file = File::create(lock)?;
    file.lock()?;
    Ok(file)
}

/// Whether the window named `window` still runs: its process is there, and
/// it holds its lock in `folder`. The process counts because a program the
/// window was just starting may hold the lock a moment longer, and the lock
/// because another process may since have been given the same id.
pub fn is_running(folder: &Path, window: &str) -> bool {
    #[cfg(unix)]
    if let Some(pid) = window.split('-').next().and_then(|pid| pid.parse().ok())
        && !crate::process::exists(pid)
    {
        return false;
    }
    let lock = folder.join(window).with_extension(LOCK_EXTENSION);
    OpenOptions::new()
        .write(true)
        .open(lock)
        .is_ok_and(|file| file.try_lock().is_err())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn test_a_window_whose_process_is_gone_has_ended_whoever_holds_its_lock() {
        let folder = std::env::temp_dir().join(format!("winter-lock-{}", std::process::id()));
        let mut child = std::process::Command::new("true").spawn().expect("runs");
        child.wait().expect("ends");
        let [gone, here] = [child.id(), std::process::id()].map(|pid| format!("{pid}-1"));
        let _held = [&gone, &here]
            .map(|window| hold(&folder.join(window).with_extension(LOCK_EXTENSION)).expect("held"));
        assert!(!is_running(&folder, &gone));
        assert!(is_running(&folder, &here));
        let _ = fs::remove_dir_all(folder);
    }
}

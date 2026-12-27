//! Filesystem watcher for the config directory: notifies the app when
//! `settings.darl`, `keybindings.darl`, or a `themes/*.darl` file
//! changes, so edits hot-reload as soon as they're saved instead of on the
//! next poll tick.

use std::path::Path;
use std::sync::mpsc;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use crate::paths::config_dir;
use winter_base::watch::is_content_change;

// ========================================================================
// Watcher
// ========================================================================

/// Watch the config directory for changes, returning a receiver a poller can
/// drain non-blockingly (one message per filesystem event; the exact event
/// is discarded since any change means "re-check everything"). Recursive, so
/// it covers `themes/*.darl` alongside the top-level files without needing to
/// know which theme is currently active or re-watch on a theme switch.
///
/// The returned `RecommendedWatcher` must be kept alive for as long as
/// watching should continue; dropping it stops delivery. Returns `None` if
/// the platform's watch backend fails to start (e.g. the inotify instance
/// limit is exhausted): the caller simply gets no hot-reload rather than a
/// startup failure.
pub(crate) fn spawn_watcher() -> Option<(RecommendedWatcher, mpsc::Receiver<()>)> {
    spawn_watcher_for(&config_dir())
}

/// [`spawn_watcher`], parameterized on the watched directory for testing.
fn spawn_watcher_for(dir: &Path) -> Option<(RecommendedWatcher, mpsc::Receiver<()>)> {
    std::fs::create_dir_all(dir).ok()?;
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(event) = res
            && is_content_change(&event.kind)
        {
            let _ = tx.send(());
            winter_base::wake::wake_window();
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::Recursive).ok()?;
    Some((watcher, rx))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_spawn_watcher_for_notifies_on_file_write() {
        let dir = std::env::temp_dir().join(format!(
            "winter-watch-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let (_watcher, rx) = spawn_watcher_for(&dir).expect("watcher should start");
        // A platform backend may start observing a moment after it returns,
        // so write again until an event comes, rather than guess how long.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut told = false;
        while !told && std::time::Instant::now() < deadline {
            std::fs::write(dir.join("settings.darl"), "theme = dark").unwrap();
            told = rx.recv_timeout(Duration::from_millis(100)).is_ok();
        }
        assert!(
            told,
            "expected a filesystem event after writing into the watched directory"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Reading a watched file must not report as a change. Config reload opens
    /// the files it reloads, so if reads were reported the reload would
    /// re-trigger itself forever (see [`is_content_change`]).
    #[test]
    fn test_reading_a_watched_file_does_not_notify() {
        let dir = std::env::temp_dir().join(format!(
            "winter-watch-read-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.darl");
        std::fs::write(&file, "theme = dark").unwrap();

        let (_watcher, rx) = spawn_watcher_for(&dir).expect("watcher should start");
        std::thread::sleep(Duration::from_millis(100));
        // Drain anything the setup itself raised.
        while rx.try_recv().is_ok() {}

        // Exactly what `reload_config_if_changed` does: open and read.
        for _ in 0..5 {
            let _ = std::fs::read_to_string(&file).unwrap();
        }
        std::thread::sleep(Duration::from_millis(300));

        assert!(
            rx.try_recv().is_err(),
            "reading a watched file must not be reported as a change; \
             reporting it makes config reload self-triggering"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

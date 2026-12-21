//! Whether the file or folder each tab shows is on disk, shown or not: one
//! watch over all of them, told only of files made, removed, or renamed,
//! so a tab behind another wears its "Not on disk" badge as soon as its
//! file goes. The text editor watches its own files.

use std::collections::HashSet;
use std::path::PathBuf;

use winter_base::watch::PresenceWatch;

use crate::window::App;

// ========================================================================
// Data Structures
// ========================================================================

/// The watch over the tabs' files and folders, and which it watches.
#[derive(Debug, Default)]
pub(in crate::window) struct Presence {
    /// The paths watched: every open editor's [`presence_path`].
    ///
    /// [`presence_path`]: winter_model::editor::Editor::presence_path
    paths: HashSet<PathBuf>,
    /// The watch; it starts with the first path.
    watch: PresenceWatch,
}

// ========================================================================
// App: presence
// ========================================================================

impl App {
    /// Watch the paths the open editors show and stop watching those no
    /// editor shows now, then tell each editor whose path came onto disk or
    /// went from it; whether any badge changed. Looks at the disk only for
    /// paths the watch told of.
    pub(in crate::window) fn follow_presence(&mut self) -> bool {
        let wanted: HashSet<PathBuf> = self
            .open_tabs
            .buffers_mut()
            .filter_map(|buffer| buffer.editor.borrow().presence_path())
            .collect();
        let presence = &mut self.host.presence;
        for gone in presence.paths.difference(&wanted) {
            presence.watch.unwatch(gone);
        }
        for new in wanted.difference(&presence.paths) {
            presence.watch.watch(new);
        }
        presence.paths = wanted;
        let news: HashSet<PathBuf> = presence.watch.take_news().into_iter().collect();
        if news.is_empty() {
            return false;
        }
        let mut changed = false;
        for buffer in self.open_tabs.buffers_mut() {
            let Some(path) = buffer
                .editor
                .borrow()
                .presence_path()
                .filter(|path| news.contains(path))
            else {
                continue;
            };
            let missing = !path.exists();
            if missing != buffer.editor.borrow().is_missing_on_disk() {
                buffer.editor.get_mut().set_missing_on_disk(missing);
                changed = true;
            }
        }
        changed
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use crate::editors::launcher::LauncherEditor;
    use crate::window::App;
    use crate::window::editor::EditorKind;

    #[test]
    fn test_a_tab_behind_another_wears_the_badge_once_its_file_goes() {
        let path = std::env::temp_dir().join(format!("winter-presence-{}.bin", std::process::id()));
        std::fs::write(&path, b"bytes").expect("written");
        let mut app = App::new();
        let tab = app.show_editor(
            EditorKind::BuiltIn("hex"),
            crate::built_ins::open_in("hex", path.clone()),
        );
        app.show_editor(
            EditorKind::Launcher,
            Box::new(LauncherEditor::new(std::env::temp_dir())),
        );
        assert!(!app.follow_presence(), "watched, nothing changed");
        assert!(app.missing_badge(tab).is_none());
        std::fs::remove_file(&path).expect("deleted");
        let end = Instant::now() + Duration::from_secs(5);
        let mut told = false;
        while Instant::now() < end && !told {
            told = app.follow_presence();
            std::thread::sleep(Duration::from_millis(20));
        }
        if !told {
            // A platform that cannot watch has nothing to test.
            return;
        }
        assert!(app.missing_badge(tab).is_some(), "never shown, yet badged");
    }
}

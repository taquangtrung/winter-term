//! The file browser over somewhere other than the local disk: as root, in a
//! Docker container, or on an SSH host (see [`winter_base::remote`]). The browser
//! is the same one; these open it at a remote path, and ask for the sudo
//! password first where browsing as root needs it. The focused file reopens
//! as root the same way. A remote file is read off the window's thread, since
//! a far host or `sudo` can take seconds to answer, and its tab opens once it
//! is read.

use std::io;
use std::path::PathBuf;

use winter_base::remote::{self, Kind, Method, Remote, RemoteError};
use winter_field::Field;
use winter_model::background::Background;
use winter_model::editor::{OpenTarget, Page};
use winter_model::input::Key;
use winter_model::layout::TabId;
use winter_model::modal::EditOutcome;
use winter_model::text_file::{self, LoadedFile};
use winter_text::TextEditor;

use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::editor::notice::HostNotice;
use crate::window::input::overlay::{Overlay, PasswordInput, Reopen, RootTarget};

// ========================================================================
// Constants
// ========================================================================

/// What the password dialog asks.
pub(in crate::window) const PASSWORD_LABEL: &str = "Password for sudo";

/// The name of the thread a remote file is read on.
const READ_THREAD: &str = "remote-read";

// ========================================================================
// Data Structures
// ========================================================================

/// A remote file being read off the window's thread, to open in a tab once
/// read.
pub(in crate::window) struct RemoteRead {
    /// The read, answering with the file's text or why it could not.
    read: Background<io::Result<LoadedFile>>,
    /// The tab the new one takes the place of, for a reopen; closed once
    /// the new one opens, so a failed read leaves it as it was.
    replaces: Option<TabId>,
    /// The file and where in it to land.
    target: OpenTarget,
}

// ========================================================================
// App: remote browsing
// ========================================================================

impl App {
    /// The file browser as root, over the focused pane's directory. Where
    /// sudo wants a password first, it is asked for before anything lists.
    pub(in crate::window) fn open_root_browser(&mut self) {
        let start = Remote::sudo(&self.focused_start_dir()).to_path();
        self.open_as_root(RootTarget::Browse(start));
    }

    /// The focused text editor's file again, in place of its tab and at the
    /// same line: as root where it is the user's, as the user where it is
    /// root's. A file with unsaved edits stays as it is until they are
    /// saved, since the new tab reads the file from disk.
    pub(in crate::window) fn toggle_open_as_root(&mut self) {
        let Some(target) = self.focused_text() else {
            self.notify(HostNotice::NoLocalFileForRoot);
            return;
        };
        let replaces = self.layout().focused();
        if let Some(slot) = self.open_tabs.page(&replaces)
            && slot
                .page
                .as_editor()
                .is_some_and(|editor| editor.is_dirty())
        {
            self.notify(HostNotice::SaveBeforeReopen(slot.page.title()));
            return;
        }
        match remote::remote_of(&target.path) {
            None => {
                let file = as_root(target);
                self.open_as_root(RootTarget::Reopen(Reopen { file, replaces }));
            }
            Some(at) if at.method == Method::Sudo => {
                let path = PathBuf::from(&at.path);
                self.open_path_editor(OpenTarget { path, ..target });
                self.close_editor(replaces);
            }
            // In a container or on a host, root is that side's to give.
            Some(_) => self.notify(HostNotice::NoLocalFileForRoot),
        }
    }

    /// The focused text editor's text written to its file through `sudo`,
    /// for a file this user may not write, then the file reopened as root
    /// in place of its tab, as [`Self::toggle_open_as_root`] does.
    pub(in crate::window) fn save_as_root(&mut self) {
        let Some(target) = self.focused_local_text() else {
            self.notify(HostNotice::NoLocalFileForRoot);
            return;
        };
        let replaces = self.layout().focused();
        let file = as_root(target);
        self.open_as_root(RootTarget::Save(Reopen { file, replaces }));
    }

    /// `target`'s file on this machine, opened as root.
    pub(in crate::window) fn open_file_as_root(&mut self, target: OpenTarget) {
        self.open_as_root(RootTarget::Edit(as_root(target)));
    }

    /// Open `target` once sudo is ready, asking for its password first
    /// where it wants one.
    fn open_as_root(&mut self, target: RootTarget) {
        if !remote::sudo_available() {
            self.notify(HostNotice::SudoUnavailable);
            return;
        }
        match remote::sudo_ready() {
            true => self.open_root_target(target),
            false => self.open_overlay(Overlay::Password(PasswordInput {
                field: Field::line(""),
                then: target,
            })),
        }
    }

    /// Open `target` now that sudo is ready.
    fn open_root_target(&mut self, target: RootTarget) {
        match target {
            RootTarget::Browse(dir) => self.open_browser_at(dir),
            RootTarget::Edit(file) => self.open_path_editor(file),
            RootTarget::Reopen(Reopen { file, replaces }) => {
                self.record_recent_file(&file.path);
                self.read_remote_text(file, Some(replaces));
            }
            RootTarget::Save(reopen) => {
                let written = self.open_tabs.page_mut(&reopen.replaces).and_then(|slot| {
                    let editor = slot.page.as_editor_mut()?;
                    Some(editor.write_to(&reopen.file.path))
                });
                match written {
                    Some(Ok(())) => self.open_root_target(RootTarget::Reopen(reopen)),
                    Some(Err(error)) => {
                        self.notify(HostNotice::RootSaveFailed(error.to_string()));
                    }
                    None => self.notify(HostNotice::NoLocalFileForRoot),
                }
            }
        }
    }

    /// Start reading `target`'s remote file off the window's thread; its
    /// tab opens once it is read, in place of `replaces` where given.
    pub(in crate::window) fn read_remote_text(
        &mut self,
        target: OpenTarget,
        replaces: Option<TabId>,
    ) {
        let path = target.path.clone();
        let read = Background::start(READ_THREAD, move |_| text_file::load(&path));
        self.notify(HostNotice::Reading(file_name(&target)));
        self.host.remote_reads.push(RemoteRead {
            read,
            replaces,
            target,
        });
    }

    /// Open the tabs of the remote reads that finished; whether any did.
    /// One still under way wakes the window as it lands.
    pub(in crate::window) fn take_remote_reads(&mut self) -> bool {
        let mut took = false;
        for pending in std::mem::take(&mut self.host.remote_reads) {
            // Asked before the answer is looked for: done, its answer is there.
            let done = pending.read.is_done();
            match pending.read.poll() {
                Some(read) => {
                    took = true;
                    self.open_read_text(pending.target, pending.replaces, read);
                }
                // Done with no answer: the read could not start.
                None if done => took = true,
                None => self.host.remote_reads.push(pending),
            }
        }
        took
    }

    /// Open `target`'s file from `read`, its text read already, closing
    /// `replaces` once it is open; say why where it could not be read.
    fn open_read_text(
        &mut self,
        target: OpenTarget,
        replaces: Option<TabId>,
        read: io::Result<LoadedFile>,
    ) {
        match read.and_then(|loaded| TextEditor::loaded(target, loaded)) {
            Ok(mut editor) => {
                let outcome = editor.on_resume();
                let tab = self.show_editor(EditorKind::Text, Box::new(editor));
                self.act_on_editor_outcome(tab, outcome);
                if let Some(old) = replaces {
                    self.close_editor(old);
                }
            }
            Err(error) => self.notify(HostNotice::OpenFailed(error.to_string())),
        }
    }

    /// The file browser over the list of targets of `kind`, the running
    /// containers or the configured SSH hosts, to pick one and go into it.
    pub(in crate::window) fn open_target_browser(&mut self, kind: Kind) {
        if remote::targets(kind).is_empty() {
            self.notify(match kind {
                Kind::Docker => HostNotice::NoContainers,
                Kind::Ssh => HostNotice::NoHosts,
            });
            return;
        }
        self.open_browser_at(remote::targets_path(kind));
    }

    /// Route one key into the password dialog: `Enter` hands the password
    /// to sudo and, once taken, opens what waited on it as root.
    pub(in crate::window) fn handle_password_key(&mut self, key: &Key) {
        let Some(Overlay::Password(input)) = &mut self.parts.overlay else {
            return;
        };
        self.dirty = true;
        match input.field.on_key(&key.typed()) {
            EditOutcome::Submit => {
                let password = input.field.text().to_string();
                let then = input.then.clone();
                self.parts.overlay = None;
                match remote::sudo_authenticate(&password) {
                    Ok(()) => self.open_root_target(then),
                    Err(RemoteError::Failed(reason)) => self.notify(HostNotice::SudoFailed(reason)),
                    Err(RemoteError::NeedsPassword) => self.notify(HostNotice::SudoRefused),
                }
            }
            EditOutcome::Cancel => self.parts.overlay = None,
            _ => {}
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The name of `target`'s file, as a notice says it.
fn file_name(target: &OpenTarget) -> String {
    target.path.file_name().map_or_else(
        || target.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// `target` on this machine, reached through `sudo`, at the same place.
fn as_root(target: OpenTarget) -> OpenTarget {
    let path = Remote::sudo(&target.path).to_path();
    OpenTarget { path, ..target }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::window::editor::EditorKind;
    use winter_model::editor::{Editor, EditorOutcome, Nav, Page};
    use winter_model::input::KeyCode;
    use winter_model::paint::{Frame, Span};

    /// A text editor on `/etc/hosts` holding edits not yet saved.
    struct EditedHosts;

    impl Page for EditedHosts {
        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "hosts".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::new(vec![vec![Span::plain("edited")]])
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }
    }

    impl Editor for EditedHosts {
        fn is_dirty(&self) -> bool {
            true
        }

        fn snapshot(&self) -> Option<OpenTarget> {
            Some(OpenTarget {
                column: None,
                line: Some(3),
                path: PathBuf::from("/etc/hosts"),
            })
        }
    }

    fn press(code: KeyCode) -> Key {
        Key {
            alt: false,
            code,
            ctrl: false,
            shift: false,
            sup: false,
        }
    }

    #[test]
    fn test_the_password_dialog_shows_dots_and_escape_puts_it_away() {
        let mut app = App::new();
        app.open_overlay(Overlay::Password(PasswordInput {
            field: Field::line(""),
            then: RootTarget::Browse(PathBuf::from("sudo:///etc")),
        }));
        for c in "pw".chars() {
            app.handle_password_key(&press(KeyCode::Char(c)));
        }
        let view = app.input_view().expect("a dialog");
        assert_eq!(
            view.input.as_deref(),
            Some("••"),
            "how much is typed, never what"
        );
        assert_eq!(view.label, PASSWORD_LABEL);

        app.handle_password_key(&press(KeyCode::Escape));
        assert!(app.parts.password_input().is_none());
        assert!(
            app.parts.picker().is_none(),
            "nothing is browsed without the password"
        );
    }

    #[test]
    fn test_reopening_as_root_waits_for_unsaved_edits_to_be_saved() {
        let mut app = App::new();
        let tab = app.show_editor(EditorKind::Text, Box::new(EditedHosts));

        app.toggle_open_as_root();

        assert!(app.parts.password_input().is_none(), "no password asked");
        assert_eq!(app.layout().focused(), tab, "the edited tab stays");
        assert!(app.open_tabs.page(&tab).is_some());
        let said = app.status_notice().map(|notice| notice.text);
        assert!(
            said.as_deref()
                .is_some_and(|text| text.contains("hosts before reopening it")),
            "{said:?}"
        );
    }

    /// A text editor with no unsaved edits on `path`, at line 2.
    struct SavedAt(PathBuf);

    impl Page for SavedAt {
        fn navigate(&mut self, _nav: Nav) -> EditorOutcome {
            EditorOutcome::Ignored
        }

        fn title(&self) -> String {
            "saved".to_string()
        }

        fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
            Frame::new(vec![vec![Span::plain("saved")]])
        }

        fn on_key(&mut self, _key: &Key) -> EditorOutcome {
            EditorOutcome::Ignored
        }
    }

    impl Editor for SavedAt {
        fn snapshot(&self) -> Option<OpenTarget> {
            Some(OpenTarget {
                column: None,
                line: Some(2),
                path: self.0.clone(),
            })
        }
    }

    #[test]
    fn test_toggling_a_tab_opened_as_root_opens_the_file_as_the_user_in_its_place() {
        let local = std::env::temp_dir().join(format!("winter-unroot-{}", std::process::id()));
        std::fs::write(&local, "one\ntwo\n").expect("written");
        let mut app = App::new();
        let root = Remote::sudo(&local).to_path();
        let tab = app.show_editor(EditorKind::Text, Box::new(SavedAt(root)));

        app.toggle_open_as_root();

        assert!(app.open_tabs.page(&tab).is_none(), "the root tab gave way");
        let opened = app.focused_text().expect("a text editor in front");
        assert_eq!(opened.path, local, "the file as the user");
        assert_eq!(opened.line, Some(2), "at the same line");
        let _ = std::fs::remove_file(&local);
    }

    /// `app` with what a read answered, as a finished read hands it over.
    fn finish_read(app: &mut App, read: io::Result<LoadedFile>, replaces: Option<TabId>) {
        let target = OpenTarget::file(PathBuf::from("sudo:///etc/winter-remote-read"));
        let read = Background::start("test-read", move |_| read);
        while !read.is_done() {
            std::thread::yield_now();
        }
        app.host.remote_reads.push(RemoteRead {
            read,
            replaces,
            target,
        });
        assert!(app.take_remote_reads(), "it landed");
        assert!(app.host.remote_reads.is_empty());
    }

    #[test]
    fn test_a_remote_read_that_lands_opens_its_tab_in_place_of_the_one_it_replaces() {
        let mut app = App::new();
        let old = app.show_editor(EditorKind::Text, Box::new(EditedHosts));
        let loaded = LoadedFile {
            lines: vec!["127.0.0.1 localhost".to_string()],
            shape: Default::default(),
            stamp: Default::default(),
        };
        finish_read(&mut app, Ok(loaded), Some(old));
        assert!(app.open_tabs.page(&old).is_none(), "replaced");
        let new = app.layout().focused();
        assert_eq!(
            app.open_tabs.page(&new).map(|slot| slot.kind()),
            Some(EditorKind::Text)
        );
    }

    #[test]
    fn test_a_remote_read_that_fails_leaves_the_tab_it_would_replace() {
        let mut app = App::new();
        let old = app.show_editor(EditorKind::Text, Box::new(EditedHosts));
        finish_read(&mut app, Err(io::Error::other("sudo refused")), Some(old));
        assert!(app.open_tabs.page(&old).is_some(), "kept");
        assert_eq!(app.layout().focused(), old);
    }
}

//! The file browser over somewhere other than the local disk: as root, in a
//! Docker container, or on an SSH host (see [`winter_base::remote`]). The browser
//! is the same one; these open it at a remote path, and ask for the sudo
//! password first where browsing as root needs it. The focused file reopens
//! as root the same way.

use winter_base::remote::{self, Kind, Remote, RemoteError};
use winter_field::Field;
use winter_model::editor::OpenTarget;
use winter_model::input::Key;
use winter_model::modal::EditOutcome;

use crate::window::App;
use crate::window::editor::notice::HostNotice;
use crate::window::input::overlay::{Overlay, PasswordInput, Reopen, RootTarget};

// ========================================================================
// Constants
// ========================================================================

/// What the password dialog asks.
pub(in crate::window) const PASSWORD_LABEL: &str = "Password for sudo";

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

    /// The focused text editor's file again, as root, in place of its tab
    /// and at the same line. A file with unsaved edits stays as it is until
    /// they are saved, since the new tab reads the file from disk.
    pub(in crate::window) fn reopen_as_root(&mut self) {
        let Some(target) = self.focused_local_text() else {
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
        let file = as_root(target);
        self.open_as_root(RootTarget::Reopen(Reopen { file, replaces }));
    }

    /// The focused text editor's text written to its file through `sudo`,
    /// for a file this user may not write, then the file reopened as root
    /// in place of its tab, as [`Self::reopen_as_root`] does.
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
                self.open_path_editor(file);
                self.close_editor(replaces);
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

        app.reopen_as_root();

        assert!(app.parts.password_input().is_none(), "no password asked");
        assert_eq!(app.layout().focused(), tab, "the edited tab stays");
        assert!(app.open_tabs.page(&tab).is_some());
        let said = app.status_notice().map(|notice| notice.text);
        assert!(
            said.as_deref()
                .is_some_and(|text| text.contains("hosts before reopening it as root")),
            "{said:?}"
        );
    }
}

//! The folder an extension keeps the user's files in (see
//! `extensions::UserFolder`): asked for the first time one of its commands
//! runs while its setting names none, kept as that setting, and granted to
//! the extension whenever the setting names a folder, as the window starts
//! and after the setting changes.
//!
//! The question is the file browser, choosing a folder: it opens in Winter's
//! data directory with the extension's id typed in, so `Enter` alone makes
//! and keeps a folder of the extension's own there. A folder inside the
//! configuration directory is refused: an extension able to write there
//! could rewrite the user's settings and keys.

use std::path::{Path, PathBuf};

use winter_ext_api::Command;
use winter_model::layout::TabId;
use winter_model::path::{abbreviate_home, expand_home};
use winter_model::settings_page::Scope;

use super::App;
use super::notice::{FileFailure, WindowNotice};
use super::picker::WindowOutcome;
use super::picker::sources::{BrowserSource, Chooser, Choosing};

// ========================================================================
// Data Structures
// ========================================================================

/// A command waiting for its extension's folder to be chosen, and the tab
/// that was in front when it was run.
pub(in crate::window) struct FolderQuestion {
    command: &'static Command,
    focused: TabId,
}

// ========================================================================
// App: extension folders
// ========================================================================

impl App {
    /// Whether `command` waits for its extension's folder: when the
    /// extension keeps one its setting does not name yet, the question is
    /// asked, and the command runs once it is answered.
    pub(in crate::window) fn ask_extension_folder(
        &mut self,
        command: &'static Command,
        focused: TabId,
    ) -> bool {
        let extension = command.extension;
        let Some(folder) = crate::extensions::user_folder(extension) else {
            return false;
        };
        let settings = &self.config.extension_settings;
        if settings.text(extension, &folder.setting).is_some() {
            return false;
        }
        self.host.extensions.asking = Some(FolderQuestion { command, focused });
        // Winter's own data directory is made to open in, so the
        // extension's folder is one `Enter` away; it is Winter's to make.
        let start = crate::config::data_dir()
            .filter(|dir| std::fs::create_dir_all(dir).is_ok())
            .or_else(winter_base::paths::home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let chooser = Chooser {
            choose: Box::new(|path| WindowOutcome::ExtensionFolder(path.display().to_string())),
            kind: Choosing::Folder,
            title: folder.ask.clone(),
        };
        self.open_picker(Box::new(BrowserSource::choosing(start, chooser)));
        if let Some(mut picker) = self.parts.picker_mut() {
            picker.paste(extension, std::time::Instant::now());
        }
        true
    }

    /// The folder `typed` answers the question asked: kept as the asking
    /// extension's setting, made, granted, and the command that waited run.
    /// Nothing typed keeps the folder offered.
    pub(in crate::window) fn choose_extension_folder(&mut self, typed: &str) {
        let Some(question) = self.host.extensions.asking.take() else {
            return;
        };
        let extension = question.command.extension;
        let Some(folder) = crate::extensions::user_folder(extension) else {
            return;
        };
        let chosen = match typed.trim() {
            "" => default_folder(extension),
            typed => Some(expand_home(typed)),
        };
        let Some(dir) = chosen else {
            return;
        };
        if !self.may_keep_folder(&dir) {
            return;
        }
        let key = Self::extension_setting_key(extension, &folder.setting);
        self.apply_scoped_edit(Scope::User, &key, &abbreviate_home(&dir));
        self.tell_extension_settings();
        if self.host.extensions.granted_folders.get(extension) == Some(&dir) {
            self.run_extension_command(question.command, question.focused);
        }
    }

    /// Let `extension` reach the folder its setting names, made if missing,
    /// where it was not let reach that one already.
    pub(in crate::window) fn grant_extension_folder(&mut self, extension: &'static str) {
        let Some(folder) = crate::extensions::user_folder(extension) else {
            return;
        };
        let settings = &self.config.extension_settings;
        let Some(dir) = settings.text(extension, &folder.setting).map(expand_home) else {
            return;
        };
        if self.host.extensions.granted_folders.get(extension) == Some(&dir)
            || !self.may_keep_folder(&dir)
        {
            return;
        }
        match folder.grant(&dir) {
            Ok(()) => {
                self.host.extensions.granted_folders.insert(extension, dir);
            }
            Err(error) => {
                self.notify(WindowNotice::FolderNotGranted(FileFailure {
                    error,
                    path: dir,
                }));
            }
        }
    }

    /// Whether `dir` may keep an extension's files, made if missing; says
    /// why where not.
    fn may_keep_folder(&mut self, dir: &Path) -> bool {
        if dir.starts_with(crate::config::config_dir()) {
            self.notify(WindowNotice::FolderInConfig(dir.to_path_buf()));
            return false;
        }
        match std::fs::create_dir_all(dir) {
            Ok(()) => true,
            Err(error) => {
                let failure = FileFailure {
                    error: error.to_string(),
                    path: dir.to_path_buf(),
                };
                self.notify(WindowNotice::FolderFailed(failure));
                false
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The folder offered for `extension`'s files: one of its own, named for
/// it, under Winter's data directory.
fn default_folder(extension: &str) -> Option<PathBuf> {
    crate::config::data_dir().map(|dir| dir.join(extension))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::tests::{FOLDER, GRANTED, NOTED};
    use winter_ext_api::SettingValue;

    /// `app` with the keeper's folder not chosen, whatever another test
    /// saved to the tests' `settings.darl`.
    fn unchosen(app: &mut App) {
        let none = SettingValue::Text(String::new());
        app.config.extension_settings.set("keeper", FOLDER, none);
    }

    /// The keeper's `keeper.note`, which says [`NOTED`].
    fn note() -> &'static Command {
        crate::extensions::command("keeper.note").expect("the keeper's note")
    }

    #[test]
    fn test_an_extension_s_first_command_asks_for_its_folder_and_runs_once_answered() {
        let mut app = App::new();
        unchosen(&mut app);
        let focused = app.layout().focused();
        let chosen = std::env::temp_dir().join(format!("winter-folder-{}", std::process::id()));

        app.run_extension_command(note(), focused);

        assert_eq!(
            app.parts.picker().map(|picker| picker.id()),
            Some("browser"),
            "the file browser, choosing a folder"
        );
        assert_ne!(app.parts.notice_text(), Some(NOTED), "waits for the folder");

        app.choose_extension_folder(&chosen.to_string_lossy());

        let settings = &app.config.extension_settings;
        assert_eq!(
            settings.text("keeper", FOLDER),
            Some(abbreviate_home(&chosen).as_str())
        );
        assert!(chosen.is_dir(), "made");
        assert!(GRANTED.lock().expect("granted").contains(&chosen));
        assert_eq!(app.parts.notice_text(), Some(NOTED), "the command ran");
        let _ = std::fs::remove_dir_all(chosen);
    }

    #[test]
    fn test_a_folder_in_the_configuration_folder_is_refused() {
        let mut app = App::new();
        unchosen(&mut app);
        let focused = app.layout().focused();
        app.run_extension_command(note(), focused);
        let inside = crate::config::config_dir().join("notes");

        app.choose_extension_folder(&inside.to_string_lossy());

        assert_eq!(app.config.extension_settings.text("keeper", FOLDER), None);
        assert!(!GRANTED.lock().expect("granted").contains(&inside));
    }

    #[test]
    fn test_nothing_typed_keeps_the_folder_offered() {
        let offered = default_folder("keeper").expect("a data directory");
        assert!(offered.ends_with("keeper"));
        assert!(!offered.starts_with(crate::config::config_dir()));
    }
}

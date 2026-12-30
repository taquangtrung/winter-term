//! The settings a workspace changes over `settings.darl`, as VS Code's
//! workspace settings change the user's.
//!
//! What is in force is `settings.darl` with the window's workspace's settings
//! applied over it, each through the same [`App::apply_setting`] an edit on
//! the settings page goes through. `settings.darl` itself only ever holds the
//! user's own: an edit in the User scope is saved from the file as read, not
//! from what is in force, so a workspace's setting never leaks into it.

use std::collections::BTreeMap;

use crate::config::Config;
use winter_model::settings_page::Scope;

use crate::editors::settings::SettingsEditor;
use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::notice::{Failure, WindowNotice};

// ========================================================================
// App: workspace settings
// ========================================================================

impl App {
    /// Make `name` the window's workspace, or none, and put its settings in
    /// force over `settings.darl` in place of the last one's.
    pub(in crate::window) fn enter_workspace(&mut self, name: Option<String>) {
        let settings = name
            .as_deref()
            .and_then(|name| self.workspace.store.as_ref()?.load(name))
            .map(|workspace| workspace.settings)
            .unwrap_or_default();
        if let Some(name) = &name {
            self.note_workspace_used(name);
        }
        self.workspace.active = name;
        if !(settings.is_empty() && self.workspace.settings.is_empty()) {
            self.put_settings_in_force(settings);
        }
        // The scope tabs name the workspace, or go with it.
        self.refresh_settings_page();
    }

    /// Apply the window's workspace's settings over a config just read from
    /// `settings.darl`.
    pub(in crate::window) fn apply_workspace_settings(&mut self) {
        for (key, value) in self.workspace.settings.clone() {
            self.apply_setting(&key, &value);
        }
    }

    /// Apply an edit made on the settings page in `scope`, and keep it there.
    pub(in crate::window) fn apply_scoped_edit(&mut self, scope: Scope, key: &str, value: &str) {
        match scope {
            Scope::Workspace if self.workspace.active.is_some() => {
                if self.apply_setting(key, value) {
                    self.workspace
                        .settings
                        .insert(key.to_string(), value.to_string());
                    self.save_workspace_settings();
                }
                self.dirty = true;
            }
            Scope::Workspace | Scope::User => self.apply_user_edit(key, value),
        }
    }

    /// Show on the window's Settings page, where it has one, the values now
    /// in force; the page keeps its row and scope.
    pub(in crate::window) fn refresh_settings_page(&mut self) {
        let Some(tab) = self.page_tab(EditorKind::Settings) else {
            return;
        };
        let fresh = self.build_settings_page();
        if let Some(slot) = self.open_tabs.page_mut(&tab) {
            slot.page
                .with_kind_mut(|settings: &mut SettingsEditor| settings.refresh(fresh));
        }
        self.dirty = true;
    }

    /// Stop the window's workspace setting `key`, so `settings.darl`'s value
    /// is in force again.
    pub(in crate::window) fn reset_workspace_setting(&mut self, key: &str) {
        if self.workspace.settings.remove(key).is_none() {
            return;
        }
        self.save_workspace_settings();
        let settings = std::mem::take(&mut self.workspace.settings);
        self.put_settings_in_force(settings);
        self.dirty = true;
    }

    /// Apply a User-scope edit and save it to `settings.darl`, saying so
    /// where the workspace's own setting still stands over it.
    fn apply_user_edit(&mut self, key: &str, value: &str) {
        self.apply_settings_edit(key, value);
        if self.workspace.settings.contains_key(key) {
            self.notify(WindowNotice::SettingOverridden);
        }
    }

    /// Change the user's own settings with `edit`, which says whether it
    /// changed any, and save them to `settings.darl`: the one way there, so
    /// a workspace's settings are never saved as the user's. With workspace
    /// settings in force, `edit` is run on what the file says, read again,
    /// and the workspace's settings go back over that.
    pub(in crate::window) fn edit_user_settings(&mut self, edit: impl FnOnce(&mut App) -> bool) {
        if self.workspace.settings.is_empty() {
            if edit(self) {
                self.save_settings();
            }
            return;
        }
        let (user, problem) = Config::load_checked();
        if problem.is_some() {
            // The file does not parse: the edit applies, and the file is
            // left for the user to fix.
            if edit(self) {
                self.notify(WindowNotice::SettingsNotSaved);
            }
            return;
        }
        let in_force = std::mem::replace(&mut self.config, user);
        if !edit(self) {
            self.config = in_force;
            return;
        }
        if let Err(e) = self.config.save() {
            self.notify(WindowNotice::SettingsSaveFailed(e.to_string()));
        }
        self.apply_workspace_settings();
    }

    /// Put `settings.darl`, read again, in force with `settings` over it, as
    /// the window's workspace's settings from now on.
    fn put_settings_in_force(&mut self, settings: BTreeMap<String, String>) {
        let (user, problem) = Config::load_checked();
        // A file that does not parse is reported where it is read; what was
        // in force stays under the new settings.
        if problem.is_none() {
            self.adopt_config(user);
        }
        self.workspace.settings = settings;
        self.apply_workspace_settings();
    }

    /// Write the window's workspace's settings into its file.
    fn save_workspace_settings(&mut self) {
        let Some(name) = self.workspace.active.clone() else {
            return;
        };
        let Some(store) = &self.workspace.store else {
            return;
        };
        let Some(mut workspace) = store.load(&name) else {
            return;
        };
        workspace.settings = self.workspace.settings.clone();
        if let Err(e) = store.save(&workspace) {
            self.notify(WindowNotice::WorkspaceSaveFailed(Failure {
                error: e.to_string(),
                what: name.to_string(),
            }));
        }
    }
}

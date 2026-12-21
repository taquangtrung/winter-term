//! The Extensions view, a sidebar's: every extension Winter found, those it
//! ships under Built in and the user's own under Installed, each saying
//! whether it is enabled. `Enter` enables or disables the one the cursor is
//! on, for the next reload, which Winter offers and never starts on its own;
//! the open-tool key opens the Extensions page, for grants and removal.

use misty::{Element, HostedView, ThemeToken};

use winter_model::editor::EditorOutcome;
use winter_model::paint::IconKind;

use super::{ListAct, ListRow, Mark, PanelList, PanelView, RowIcon, list_view};

// ========================================================================
// Constants
// ========================================================================

/// What the view is called, and the heading of each of its sections.
const TITLE: &str = "Extensions";
const BUILT_IN: &str = "Built in";
const INSTALLED: &str = "Installed";

/// What it says with no extension found, and under Installed with none.
const NOTHING_FOUND: &str = "No extension found";
const NONE_INSTALLED: &str = "None installed";

/// What an extension's mark says of it, and what that means in words.
const ENABLED: &str = "enabled";
const DISABLED: &str = "disabled";
const ENABLED_MEANING: &str = "Enabled";
const DISABLED_MEANING: &str = "Disabled";

/// The line under an extension whose change waits for a reload.
const AFTER_RELOAD: &str = "After a reload";

/// The icon before each extension's name.
const EXTENSION_ICON: &str = "extensions";

/// What opens the Extensions page in the main area.
const MANAGE_COMMAND: &str = "manage_extensions";

/// The keys of the rows that stand for no extension: each section's
/// heading, and the note under an empty Installed.
const BUILT_IN_KEY: usize = usize::MAX;
const INSTALLED_KEY: usize = usize::MAX - 1;
const NOTE_KEY: usize = usize::MAX - 2;

// ========================================================================
// Data Structures
// ========================================================================

/// One extension as the view lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct ExtensionEntry {
    /// Whether `settings.darl` has it enabled, as the next reload will run it.
    pub(in crate::window) enabled: bool,
    pub(in crate::window) id: String,
    /// Whether it runs now: enabled when Winter last started or reloaded.
    pub(in crate::window) running: bool,
    /// Whether Winter ships it, rather than the user installing it.
    pub(in crate::window) shipped: bool,
}

/// What the view asks of the window.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum ExtensionsRequest {
    /// Enable (`true`) or disable the extension of this id, for the next
    /// reload.
    Enable(String, bool),
}

/// Every extension Winter found, as the window last told it.
#[derive(Debug, Default)]
pub(in crate::window) struct ExtensionsView {
    entries: Vec<ExtensionEntry>,
    list: PanelList,
    /// What the user asked, for the window to take.
    request: Option<ExtensionsRequest>,
    /// Whether it came into sight since the window last filled it.
    stale: bool,
}

// ========================================================================
// ExtensionsView Implementations
// ========================================================================

impl ExtensionsView {
    /// List `entries`: the shipped ones, then the user's own, the cursor
    /// kept on the extension it was on.
    pub(in crate::window) fn set_entries(&mut self, entries: Vec<ExtensionEntry>) {
        let on = self.list.selected_row().map(|row| row.key);
        self.entries = entries;
        let mut rows = Vec::new();
        for (shipped, heading, key) in [
            (true, BUILT_IN, BUILT_IN_KEY),
            (false, INSTALLED, INSTALLED_KEY),
        ] {
            rows.push(heading_row(heading, key));
            let before = rows.len();
            for (key, entry) in self.entries.iter().enumerate() {
                if entry.shipped == shipped {
                    rows.push(entry_row(key, entry));
                }
            }
            if rows.len() == before && !shipped {
                rows.push(ListRow {
                    note: true,
                    ..heading_row(NONE_INSTALLED, NOTE_KEY)
                });
            }
        }
        if self.entries.is_empty() {
            rows.clear();
        }
        self.list.set_rows(rows);
        if let Some(key) = on.filter(|key| *key < NOTE_KEY) {
            self.list.select_key(key, false);
        }
    }

    /// What the user asked since the window last looked.
    pub(in crate::window) fn take_request(&mut self) -> Option<ExtensionsRequest> {
        self.request.take()
    }

    /// Whether it came into sight since the window last filled it.
    pub(in crate::window) fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }
}

impl PanelView for ExtensionsView {
    fn title(&self) -> String {
        TITLE.to_string()
    }

    fn list(&self) -> &PanelList {
        &self.list
    }

    fn list_mut(&mut self) -> &mut PanelList {
        &mut self.list
    }

    fn act(&mut self, act: ListAct) -> EditorOutcome {
        match act {
            ListAct::Open => {
                let entry = self
                    .list
                    .selected_row()
                    .and_then(|row| self.entries.get(row.key));
                if let Some(entry) = entry {
                    self.request =
                        Some(ExtensionsRequest::Enable(entry.id.clone(), !entry.enabled));
                }
            }
            ListAct::OpenTool => return EditorOutcome::RunAction(MANAGE_COMMAND.to_string()),
            ListAct::Refresh => self.stale = true,
            ListAct::Collapse
            | ListAct::Down
            | ListAct::Expand
            | ListAct::First
            | ListAct::Last
            | ListAct::Toggle
            | ListAct::Up => {}
        }
        EditorOutcome::Consumed
    }

    /// Asks to be filled each time it comes into sight.
    /// It watches nothing, so it lists the extensions again on every show.
    fn on_shown(&mut self) -> EditorOutcome {
        self.stale = true;
        EditorOutcome::Consumed
    }
}

impl HostedView for ExtensionsView {
    fn view(&self) -> Element<'_, Self> {
        list_view(self, NOTHING_FOUND)
    }
}

// ========================================================================
// Functions
// ========================================================================

/// A section's heading, or the note under an empty one, saying `text`,
/// keyed `key`.
fn heading_row(text: &str, key: usize) -> ListRow {
    ListRow {
        heading: true,
        key,
        label: text.to_string(),
        ..ListRow::default()
    }
}

/// The row of `entry`, the `key`th: its name, whether it is enabled, and,
/// while a change waits for a reload, a line saying so; dimmed while
/// disabled.
fn entry_row(key: usize, entry: &ExtensionEntry) -> ListRow {
    let (text, meaning, color) = match entry.enabled {
        true => (ENABLED, ENABLED_MEANING, ThemeToken::Accent),
        false => (DISABLED, DISABLED_MEANING, ThemeToken::Muted),
    };
    let action = match entry.enabled {
        true => "Enter disables it",
        false => "Enter enables it",
    };
    let pending = entry.enabled != entry.running;
    ListRow {
        icon: Some(RowIcon::new(
            IconKind::Symbol {
                name: EXTENSION_ICON,
            },
            "Extension",
            ThemeToken::Foreground,
        )),
        key,
        label: entry.id.clone(),
        mark: Some(Mark {
            color,
            icon: None,
            meaning: meaning.to_string(),
            text: text.to_string(),
        }),
        muted: !entry.enabled,
        subtitle: pending.then(|| AFTER_RELOAD.to_string()),
        tooltip: Some(format!("{}: {action}", entry.id)),
        ..ListRow::default()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, shipped: bool, enabled: bool, running: bool) -> ExtensionEntry {
        ExtensionEntry {
            enabled,
            id: id.to_string(),
            running,
            shipped,
        }
    }

    fn filled() -> ExtensionsView {
        let mut view = ExtensionsView::default();
        view.set_entries(vec![
            entry("claude", true, true, true),
            entry("docker", true, false, true),
            entry("notes", false, true, true),
        ]);
        view
    }

    #[test]
    fn test_shipped_and_installed_sit_under_their_headings_and_say_how_they_stand() {
        let view = filled();
        let labels: Vec<&str> = view
            .list
            .rows
            .iter()
            .map(|row| row.label.as_str())
            .collect();
        assert_eq!(labels, [BUILT_IN, "claude", "docker", INSTALLED, "notes"]);
        let docker = &view.list.rows[2];
        assert!(docker.muted, "disabled reads dimmed");
        assert_eq!(
            docker.mark.as_ref().map(|mark| mark.text.as_str()),
            Some(DISABLED)
        );
        assert_eq!(
            docker.subtitle.as_deref(),
            Some(AFTER_RELOAD),
            "waits for a reload"
        );
        assert_eq!(view.list.rows[1].subtitle, None, "nothing waits");

        let mut empty = ExtensionsView::default();
        empty.set_entries(vec![entry("claude", true, true, true)]);
        assert_eq!(
            empty
                .list
                .rows
                .last()
                .map(|row| (row.label.as_str(), row.note)),
            Some((NONE_INSTALLED, true))
        );
    }

    #[test]
    fn test_enter_asks_to_flip_the_extension_and_the_page_opens_on_its_key() {
        let mut view = filled();
        view.list.select_key(1, false);
        view.act(ListAct::Open);
        assert_eq!(
            view.take_request(),
            Some(ExtensionsRequest::Enable("docker".to_string(), true))
        );
        assert_eq!(view.take_request(), None, "taken once");
        assert!(matches!(
            view.act(ListAct::OpenTool),
            EditorOutcome::RunAction(command) if command == MANAGE_COMMAND
        ));
        let _ = view.on_shown();
        assert!(
            view.take_stale() && !view.take_stale(),
            "filled once in sight"
        );
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let (unnamed, unlit) = super::super::tests::control_faults_in(filled());
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}

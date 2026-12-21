//! The shortcut keys of what has the keyboard (`C-S-/`): a tab in a pane,
//! a panel's view, or the Floating Terminal. They are listed as the keys
//! reach it: its own first, then the window's bound for its context (a
//! `when` condition that holds there, taking its key ahead of the tab's),
//! then the window's bound everywhere, less any key taken already. Shown in the key-hint dialog a page at a time.

use std::collections::HashSet;

use winter_model::input::format_key;
use winter_model::input::table::KeyHelp;
use winter_model::layout::TabId;

use crate::render::KeyHintView;
use crate::window::App;
use crate::window::commands::BUILTIN;
use crate::window::input::keys::WINDOW_BLOCK;
use crate::window::input::sequence::command_label;

// ========================================================================
// Constants
// ========================================================================

/// Heads the list of a tab's keys, before what the tab is.
const KEYS_TITLE: &str = "Shortcut Keys";

/// What the list calls a terminal, by what has the keys.
const AGENT_KEYS: &str = "Agent";
const FLOATING_KEYS: &str = "Floating Terminal";
const TERMINAL_KEYS: &str = "Terminal";

/// The group of the keys bound only where they are, by a `when` condition.
const CONTEXT_GROUP: &str = "In Context";

/// The group of the window's keys bound everywhere.
const WINDOW_GROUP: &str = "Window";

/// A key list's rows, as `(keys, label)`, and its headings, each with the
/// index of the row it stands before.
type Items = Vec<(String, String)>;
type Headings = Vec<(usize, String)>;

// ========================================================================
// App: the shortcut keys in force
// ========================================================================

impl App {
    /// Show the shortcut keys in force where `focused` has the keyboard.
    pub(in crate::window) fn open_shortcut_keys(&mut self, focused: TabId) {
        let context = self.key_context(focused);
        let (name, own) = match self.open_tabs.page(&focused) {
            Some(slot) => (slot.page.title(), slot.page.keys()),
            None if context.floating => (FLOATING_KEYS.to_string(), Vec::new()),
            None if context.agent => (AGENT_KEYS.to_string(), Vec::new()),
            None => (TERMINAL_KEYS.to_string(), Vec::new()),
        };
        let in_context: Vec<KeyHelp> = self
            .when_keys
            .in_force(&context)
            .into_iter()
            .map(|binding| {
                let editor = (binding.block != WINDOW_BLOCK).then_some(binding.block.as_str());
                KeyHelp {
                    group: CONTEXT_GROUP.to_string(),
                    keys: format_key(&binding.key),
                    label: command_label(editor, &binding.command),
                }
            })
            .collect();
        let everywhere: Vec<KeyHelp> = BUILTIN
            .iter()
            .map(|builtin| KeyHelp {
                group: WINDOW_GROUP.to_string(),
                keys: self.keymap.chord_hint(builtin.id),
                label: builtin.title.to_string(),
            })
            .filter(|row| !row.keys.is_empty())
            .collect();
        let (items, headings) = grouped(in_force(own, in_context, everywhere));
        self.clear_key_help_filter();
        self.parts.key_help = Some(KeyHintView {
            anchor_rect: None,
            headings,
            items,
            title: format!("{KEYS_TITLE}: {name}"),
        });
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The rows of the keys that run: `own`, the tab's, less those a binding
/// `in_context` takes ahead of it; then those; then the window's bound
/// `everywhere`, less those either took. A tab's own rows may share a key,
/// each meaning it in a mode of its own.
fn in_force(own: Vec<KeyHelp>, in_context: Vec<KeyHelp>, everywhere: Vec<KeyHelp>) -> Vec<KeyHelp> {
    let ahead: HashSet<String> = in_context.iter().map(|row| row.keys.clone()).collect();
    let own: Vec<KeyHelp> = own
        .into_iter()
        .filter(|row| !ahead.contains(&row.keys))
        .collect();
    let mut taken = ahead;
    taken.extend(own.iter().map(|row| row.keys.clone()));
    let everywhere = everywhere
        .into_iter()
        .filter(|row| taken.insert(row.keys.clone()));
    own.into_iter()
        .chain(in_context)
        .chain(everywhere)
        .collect()
}

/// `rows` as the dialog lists them: each `(keys, label)`, and a heading
/// before the first row of each group, while there is more than one.
fn grouped(rows: Vec<KeyHelp>) -> (Items, Headings) {
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut items = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        if headings.last().is_none_or(|(_, group)| *group != row.group) {
            headings.push((index, row.group));
        }
        items.push((row.keys, row.label));
    }
    if headings.len() < 2 {
        headings.clear();
    }
    (items, headings)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::input::table::KeyHelp;

    use super::in_force;

    /// Rows of `group`, each `(keys, label)`.
    fn rows(group: &str, keys: &[(&str, &str)]) -> Vec<KeyHelp> {
        keys.iter()
            .map(|(keys, label)| KeyHelp {
                group: group.to_string(),
                keys: keys.to_string(),
                label: label.to_string(),
            })
            .collect()
    }

    #[test]
    fn test_a_key_is_listed_for_the_layer_that_takes_it_first() {
        let own = rows(
            "Git",
            &[("s", "Stage"), ("C-c", "Copy"), ("s", "Sort in log")],
        );
        let in_context = rows("In Context", &[("C-c", "Context copy")]);
        let everywhere = rows("Window", &[("s", "Window s"), ("C-t", "New Tab")]);
        let labels: Vec<String> = in_force(own, in_context, everywhere)
            .into_iter()
            .map(|row| row.label)
            .collect();
        assert_eq!(
            labels,
            ["Stage", "Sort in log", "Context copy", "New Tab"],
            "a tab's modes may share a key; the context's runs ahead of the tab's"
        );
    }
}

//! The shortcut keys of the focused tab (`C-S-/`): an editor's own, else the
//! window's, shown in the key-hint dialog a page at a time.

use winter_model::input::table::KeyHelp;
use winter_model::layout::TabId;

use crate::render::KeyHintView;
use crate::window::App;
use crate::window::commands::BUILTIN;

// ========================================================================
// Constants
// ========================================================================

/// Heads the list of a tab's keys, before what the tab is.
const KEYS_TITLE: &str = "Shortcut Keys";

/// What a terminal's key list is called: its keys are the window's.
const WINDOW_KEYS: &str = "Window";

/// A key list's rows, as `(keys, label)`, and its headings, each with the
/// index of the row it stands before.
type Items = Vec<(String, String)>;
type Headings = Vec<(usize, String)>;

// ========================================================================
// App: the tab's keys
// ========================================================================

impl App {
    /// Show the keys of the focused tab: an editor's own, read from the
    /// tables it dispatches by, else every window command bound to a key.
    pub(in crate::window) fn open_shortcut_keys(&mut self, focused: TabId) {
        let (title, items, headings) = match self.open_tabs.page(&focused) {
            Some(slot) => {
                let (items, headings) = grouped(slot.page.keys());
                (
                    format!("{KEYS_TITLE}: {}", slot.page.title()),
                    items,
                    headings,
                )
            }
            None => {
                let items = BUILTIN
                    .iter()
                    .map(|builtin| (self.keymap.chord_hint(builtin.id), builtin.title))
                    .filter(|(chord, _)| !chord.is_empty())
                    .map(|(chord, title)| (chord, title.to_string()))
                    .collect();
                (format!("{KEYS_TITLE}: {WINDOW_KEYS}"), items, Vec::new())
            }
        };
        self.clear_key_help_filter();
        self.parts.key_help = Some(KeyHintView {
            anchor_rect: None,
            headings,
            items,
            title,
        });
        self.dirty = true;
    }
}

// ========================================================================
// Functions
// ========================================================================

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

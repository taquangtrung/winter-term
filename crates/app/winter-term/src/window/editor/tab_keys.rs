//! The keys of the focused tab (`F1 h`): an editor's own, else the
//! window's, shown in the key-hint dialog a page at a time.

use winter_model::layout::TabId;

use crate::render::KeyHintView;
use crate::window::App;
use crate::window::commands::BUILTIN;

// ========================================================================
// Constants
// ========================================================================

/// Heads the list of a tab's keys, before what the tab is.
const KEYS_TITLE: &str = "Keys";

/// What a terminal's key list is called: its keys are the window's.
const WINDOW_KEYS: &str = "Window";

// ========================================================================
// App: the tab's keys
// ========================================================================

impl App {
    /// Show the keys of the focused tab: an editor's own, read from the
    /// tables it dispatches by, else every window command bound to a key.
    pub(in crate::window) fn open_tab_keys(&mut self, focused: TabId) {
        let (title, items): (String, Vec<(String, String)>) = match self.open_tabs.page(&focused) {
            Some(slot) => {
                let items = slot
                    .page
                    .keys()
                    .into_iter()
                    .map(|help| (help.keys, help.label))
                    .collect();
                (format!("{KEYS_TITLE}: {}", slot.page.title()), items)
            }
            None => {
                let items = BUILTIN
                    .iter()
                    .map(|builtin| (self.keymap.chord_hint(builtin.id), builtin.title))
                    .filter(|(chord, _)| !chord.is_empty())
                    .map(|(chord, title)| (chord, title.to_string()))
                    .collect();
                (format!("{KEYS_TITLE}: {WINDOW_KEYS}"), items)
            }
        };
        self.parts.key_help = Some(KeyHintView {
            anchor_rect: None,
            items,
            title,
        });
        self.dirty = true;
    }
}

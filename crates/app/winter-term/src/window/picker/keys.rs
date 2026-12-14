//! The keys every picker answers, as a key table like every editor's: listed
//! in the Keys editor, described by `F1 k`, and rebound by lines with
//! `in="picker"` in `keybindings.darl`.
//!
//! A key no table binds goes to the source (the browser's `Tab`) and then to
//! the query, which takes the Emacs keys of every input field.

use misty::picker::PickerAct;
use winter_model::input::table::{Binding, KeyTable, Listed};

// ========================================================================
// Constants
// ========================================================================

/// The picker's keys, block `picker`.
pub(crate) const KEYS: KeyTable<PickerAct> = KeyTable {
    block: "picker",
    bindings: &[
        Binding {
            action: PickerAct::Accept,
            id: "accept",
            keys: &["RET"],
            label: "Run the Row's First Action",
        },
        Binding {
            action: PickerAct::ActionMenu,
            id: "action_menu",
            keys: &["C-m", "C-RET"],
            label: "Show the Row's Actions",
        },
        Binding {
            action: PickerAct::TogglePanel,
            id: "toggle_panel",
            keys: &["F6"],
            label: "Toggle Preview",
        },
        Binding {
            action: PickerAct::Save,
            id: "save",
            keys: &["F3", "C-S-s"],
            label: "Save the Rows to a Buffer",
        },
        Binding {
            action: PickerAct::Next,
            id: "next",
            keys: &["C-n", "<down>"],
            label: "Next Row",
        },
        Binding {
            action: PickerAct::Previous,
            id: "previous",
            keys: &["C-p", "<up>"],
            label: "Previous Row",
        },
        Binding {
            action: PickerAct::NextSection,
            id: "next_section",
            keys: &["C-o", "M-]"],
            label: "Next Section",
        },
        Binding {
            action: PickerAct::PreviousSection,
            id: "previous_section",
            keys: &["C-S-o", "M-["],
            label: "Previous Section",
        },
        Binding {
            action: PickerAct::PageDown,
            id: "page_down",
            keys: &["<next>"],
            label: "A Page Down",
        },
        Binding {
            action: PickerAct::PageUp,
            id: "page_up",
            keys: &["<prior>"],
            label: "A Page Up",
        },
        Binding {
            action: PickerAct::HistoryPrevious,
            id: "history_previous",
            keys: &["M-p"],
            label: "Earlier Query",
        },
        Binding {
            action: PickerAct::HistoryNext,
            id: "history_next",
            keys: &["M-n"],
            label: "Later Query",
        },
        Binding {
            action: PickerAct::Close,
            id: "close",
            keys: &["ESC", "C-g"],
            label: "Close",
        },
    ],
    configurable: true,
    title: "Picker",
};

/// The picker's key tables, for the one list the Keys editor shows and
/// `keybindings.darl` rebinds by.
pub(crate) const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

// ========================================================================
// Functions
// ========================================================================

/// The hint the picker's hints line shows for `act`: its first key and
/// its label, or `None` for an act the table binds to no key.
pub(crate) fn hint(act: PickerAct) -> Option<String> {
    let binding = KEYS.bindings.iter().find(|binding| binding.action == act)?;
    let key = binding.keys.first()?;
    Some(format!("{key} {}", binding.label))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::input::table::{find, invalid_specs, repeated_ids};
    use winter_model::input::{Key, KeyCode};

    use super::*;

    #[test]
    fn test_every_picker_key_parses_and_has_an_id_of_its_own() {
        assert!(
            invalid_specs(&KEYS).is_empty(),
            "{:?}",
            invalid_specs(&KEYS)
        );
        assert!(repeated_ids(&KEYS).is_empty());
    }

    #[test]
    fn test_the_designs_keys_reach_their_acts() {
        let act = |key: Key| find(&KEYS, &key);
        assert_eq!(act(Key::plain(KeyCode::F(4))), None, "F4 replays a macro");
        assert_eq!(
            act(Key::with_ctrl(KeyCode::Char('m'))),
            Some(PickerAct::ActionMenu)
        );
        assert_eq!(
            act(Key::with_ctrl(KeyCode::Enter)),
            Some(PickerAct::ActionMenu)
        );
        assert_eq!(act(Key::plain(KeyCode::F(6))), Some(PickerAct::TogglePanel));
        assert_eq!(act(Key::plain(KeyCode::Enter)), Some(PickerAct::Accept));
    }
}

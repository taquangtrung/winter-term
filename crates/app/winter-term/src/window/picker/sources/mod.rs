//! One source per picker, and their actions' key tables.
//!
//! - `browser`: the file browser, a directory at a time.
//! - `files`: the file pickers, a project's files or a directory's.
//! - `listing`: a fixed list of rows the window built, each doing what its
//!   outcomes say; most pickers are one.
//! - `lists`: the listings over what the window holds: recent, buffers,
//!   panes, directories, the clipboard history, the shell's history.
//! - `locate`: the whole disk, searched by name.
//! - `skim`: the live pickers, Skim and the outline.
//! - `search`: project search and the Todo picker.
//! - `stream`: rows streamed from a program's output.
//! - [`subject`]: what a row shows, a file, a folder, a buffer, and the
//!   actions that follow from it, the same in every picker.
//! - `symbols`: the definitions across a project.
//! - `typed`: a picker whose query is the answer.
//!
//! A row's actions are bound in one table, `picker.rows`, and a picker's
//! own in a table of its own (`picker.search`), with no keys until the user
//! binds some: a key bound there runs its action on the selected row, with
//! no menu, in any picker whose row offers it.

mod browser;
mod extension;
mod files;
pub(in crate::window) mod listing;
mod lists;
mod locate;
mod search;
mod skim;
mod stream;
pub(in crate::window) mod subject;
mod symbols;
pub(in crate::window) mod typed;

pub(in crate::window) use browser::{BrowserPlace, BrowserSource, create_file};
pub(in crate::window) use browser::{Chooser, Choosing};
pub(in crate::window) use extension::{ExtensionChoice, ExtensionSource, PickerLink};
pub(in crate::window) use files::FileSource;
pub(in crate::window) use listing::{Entry, Listing};
pub(in crate::window) use lists::{BURIED_HINT, CLIP_HISTORY, SHELL_HISTORY, pane_hint};
pub(in crate::window) use locate::LocateSource;
pub(in crate::window) use search::{PdfSearch, ProjectSearch, TodoSearch, pattern_regex};
pub(in crate::window) use skim::{LiveLines, color_live_rows};
pub(in crate::window) use symbols::{SYMBOLS_PICKER, SymbolSource};
pub(in crate::window) use typed::Typed;

use misty::AnyIcon;
use misty::picker::{ActionId, PickerSession, Row, Source};
use winter_model::input::Key;
use winter_model::input::table::{Binding, KeyTable, Listed, find};
use winter_model::paint::IconKind;

use crate::window::App;
use crate::window::picker::Preview;
use crate::window::picker::WindowOutcome;

// ========================================================================
// Constants
// ========================================================================

/// Project search's own action, on every line it lists rather than the
/// selected one.
const SEARCH_KEYS: KeyTable<ActionId> = KeyTable {
    block: "picker.search",
    bindings: &[
        // `M-%` replaces in the text editor too.
        Binding {
            action: search::REPLACE,
            id: "replace",
            keys: &["M-%"],
            label: "Replace in Every Line Listed…",
        },
    ],
    configurable: true,
    title: "Picker: Search",
};

/// The sources' action tables, for the one list the Keys editor shows and
/// `keybindings.darl` rebinds by.
pub(crate) const KEY_TABLES: &[&dyn Listed] = &[&browser::KEYS, &subject::KEYS, &SEARCH_KEYS];

// ========================================================================
// Traits
// ========================================================================

/// A row's icon named by what it depicts, as Winter's bundled icons
/// resolve it: the icon name misty's rows carry.
pub(in crate::window) trait IconRow {
    /// This row with the icon `kind` resolves to, or none when nothing is
    /// bundled for it.
    fn with_icon_kind(self, kind: IconKind) -> Self;
}

impl IconRow for Row {
    fn with_icon_kind(self, kind: IconKind) -> Self {
        match crate::icons::name_for(&kind) {
            Some(name) => self.with_icon(AnyIcon::from(name).colored()),
            None => self,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The action `key` runs in `picker`: the picker's own, else the row
/// action it is bound to, where the selected row offers it.
pub(in crate::window) fn action_for(
    picker: &PickerSession<WindowOutcome, Preview>,
    key: &Key,
) -> Option<ActionId> {
    let own = match picker.id() {
        "search_project" => find(&SEARCH_KEYS, key),
        _ => None,
    };
    own.or_else(|| {
        let id = find(&subject::KEYS, key)?.id();
        let offered = picker
            .selected_actions()
            .iter()
            .any(|action| action.id == id);
        offered.then_some(id)
    })
}

/// A fresh source for the picker named `id`, when it lists what the window
/// holds and so cannot read it again itself on resume; `None` for one that
/// can.
pub(in crate::window) fn rebuild(
    app: &mut App,
    id: &str,
) -> Option<Box<dyn Source<WindowOutcome, Preview>>> {
    let focused = app.layout().focused();
    let listing = match id {
        "buffers" => app.buffer_listing(),
        "clip_history" => {
            let copied = app.clip_history_entries();
            app.clip_history_listing(&copied)
        }
        "commands" => app.command_palette(),
        "panes" => app.pane_listing(),
        "recent" => return Some(Box::new(app.recent_listing())),
        "recent_dirs" => app.recent_dir_listing(focused),
        "shell_history" => app.shell_history_listing(),
        _ => return None,
    };
    Some(Box::new(listing))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use misty::picker::{PickerMemory, RowKey};
    use winter_model::input::KeyCode;
    use winter_model::input::table::set_overrides;

    use super::subject::{BufferRow, RowAct, Subject};
    use super::*;
    use crate::window::editor::buffers::BufferId;

    /// A picker over one row showing `subject`, selected.
    fn picker_of(subject: Subject) -> PickerSession<WindowOutcome, Preview> {
        let mut list = Listing::new("test_rows", "Rows");
        list.push(Entry::showing(Row::new(RowKey(0), "a row"), subject));
        let mut picker = PickerSession::synchronous(Box::new(list), PickerMemory::default());
        picker.preselect(RowKey(0));
        picker
    }

    #[test]
    fn test_a_row_key_the_user_binds_runs_where_the_selected_row_offers_it() {
        let alt_enter = Key::with_alt(KeyCode::Enter);
        let file = picker_of(Subject::File(PathBuf::from("/work/notes.txt")));
        assert_eq!(action_for(&file, &alt_enter), None, "unbound until bound");

        let bound = HashMap::from([("open_beside".to_string(), vec!["M-RET".to_string()])]);
        set_overrides(HashMap::from([(subject::KEYS.block.to_string(), bound)]));
        assert_eq!(
            action_for(&file, &alt_enter),
            Some(RowAct::OpenBeside.id()),
            "in any picker listing a file"
        );
        let buffer = picker_of(Subject::Buffer(BufferRow {
            buffer: BufferId(1),
            tab: None,
        }));
        assert_eq!(
            action_for(&buffer, &alt_enter),
            None,
            "a buffer's row has no such action, so the key goes on to the query"
        );
        set_overrides(HashMap::new());
    }
}

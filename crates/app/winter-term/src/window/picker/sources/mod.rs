//! One source per picker, and their actions' key tables.
//!
//! - `browser`: the file browser, a directory at a time.
//! - `files`: the file pickers, a project's files or a directory's.
//! - `listing`: a fixed list of rows the window built, each doing what its
//!   outcomes say; most pickers are one.
//! - `lists`: the listings over what the window holds: recent, buffers,
//!   panes, directories, the clipboard ring, the shell's history.
//! - `locate`: the whole disk, searched by name.
//! - `skim`: the live pickers, Skim and the outline.
//! - `search`: project search and the Todo picker.
//! - `stream`: rows streamed from a program's output.
//! - `symbols`: the definitions across a project.
//! - `typed`: a picker whose query is the answer.
//!
//! A source's actions have a key table of their own, under the picker's
//! block (`picker.buffers`), with no keys until the user binds some: a key
//! bound there runs its action on the selected row, with no menu.

mod browser;
mod extension;
mod files;
pub(in crate::window) mod listing;
mod lists;
mod locate;
mod search;
mod skim;
mod stream;
mod symbols;
pub(in crate::window) mod typed;

pub(in crate::window) use browser::{BrowserSource, create_file};
pub(in crate::window) use browser::{Chooser, Choosing};
pub(in crate::window) use extension::{ExtensionChoice, ExtensionSource, PickerLink};
pub(in crate::window) use files::FileSource;
pub(in crate::window) use listing::{Entry, Listing};
pub(in crate::window) use lists::{CLIP_RING, SHELL_HISTORY};
pub(in crate::window) use locate::LocateSource;
pub(in crate::window) use search::{PdfSearch, ProjectSearch, TodoSearch, pattern_regex};
pub(in crate::window) use skim::{LiveLines, color_live_rows};
pub(in crate::window) use symbols::{SYMBOLS_PICKER, SymbolSource};
pub(in crate::window) use typed::Typed;

use misty::picker::{ActionId, Row, Source};
use winter_model::input::Key;
use winter_model::input::table::{Binding, KeyTable, Listed, find};
use winter_model::paint::IconKind;

use crate::window::App;
use crate::window::picker::Preview;
use crate::window::picker::WindowOutcome;

// ========================================================================
// Constants
// ========================================================================

/// The buffers' actions.
const BUFFER_KEYS: KeyTable<ActionId> = KeyTable {
    block: "picker.buffers",
    bindings: &[Binding {
        action: lists::KILL_BUFFER.id,
        id: "kill_buffer",
        keys: &[],
        label: "Kill the Selected Buffer",
    }],
    configurable: true,
    title: "Picker: Buffers",
};

/// The file pickers' actions.
const FILE_KEYS: KeyTable<ActionId> = KeyTable {
    block: "picker.files",
    bindings: &[
        Binding {
            action: files::OPEN,
            id: "open",
            keys: &[],
            label: "Open the Selected File",
        },
        Binding {
            action: files::OPEN_BESIDE,
            id: "open_beside",
            keys: &[],
            label: "Open the Selected File Beside",
        },
    ],
    configurable: true,
    title: "Picker: Files",
};

/// The searches' actions.
const SEARCH_KEYS: KeyTable<ActionId> = KeyTable {
    block: "picker.search",
    bindings: &[
        Binding {
            action: files::OPEN,
            id: "open",
            keys: &[],
            label: "Open at the Selected Line",
        },
        Binding {
            action: files::OPEN_BESIDE,
            id: "open_beside",
            keys: &[],
            label: "Open at the Selected Line Beside",
        },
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
pub(crate) const KEY_TABLES: &[&dyn Listed] =
    &[&browser::KEYS, &BUFFER_KEYS, &FILE_KEYS, &SEARCH_KEYS];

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
            Some(name) => self.with_icon(name),
            None => self,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The action a key is bound to in the table of the picker named `id`.
pub(in crate::window) fn action_for(id: &str, key: &Key) -> Option<ActionId> {
    let table = match id {
        "buffers" => &BUFFER_KEYS,
        "find_file" | "find_project_file" => &FILE_KEYS,
        "search_pdf" | "search_project" | "list_todos" => &SEARCH_KEYS,
        _ => return None,
    };
    find(table, key)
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
        "clip_ring" => {
            let copied = app.clip_ring_entries();
            app.clip_ring_listing(&copied)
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

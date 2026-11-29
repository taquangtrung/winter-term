//! The workspace symbol picker (`C-M-o`): every function, type, module, and
//! section the focused tab's project defines, as each file's grammar scopes
//! them, with no language server. They come from the project's index
//! ([`winter_text::index::Index`]), read on a thread of its own and sent a
//! file at a time, so the picker opens at once and fills as files are read;
//! a file read before is read again only once it changed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use misty::picker::{
    Action, ActionId, Batch, Feed, MatchOn, Matching, PreviewKind, Resume, Row, RowKey, Source,
};
use winter_base::wake::wake_window;
use winter_model::editor::OpenTarget;
use winter_model::paint::IconKind;
use winter_model::path::abbreviate_home;
use winter_text::index::{Index, Symbol};

use crate::window::picker::sources::IconRow;
use crate::window::picker::{FilePreview, Preview, WindowOutcome};

// ========================================================================
// Constants
// ========================================================================

/// The picker's id, and what a buffer of its rows is called.
pub(in crate::window) const SYMBOLS_PICKER: &str = "workspace_symbols";
const SYMBOLS_NAME: &str = "Symbols";

/// Said when nothing could list the project's files.
const NO_FILES: &str = "no files listed: not a git repository, and ripgrep (rg) is not installed";

/// The indexing thread's name.
const THREAD_NAME: &str = "picker-symbols";

/// The actions of a symbol's row: go to it here, or beside.
const OPEN: ActionId = ActionId("open");
const OPEN_BESIDE: ActionId = ActionId("open_beside");

/// Each kind of definition's icon, by the kind the index names; any other
/// kind takes [`OTHER_ICON`].
const KIND_ICONS: [(&str, &str); 13] = [
    ("class", "symbol-class"),
    ("constant", "symbol-constant"),
    ("entry", "symbol-key"),
    ("enum", "symbol-enum"),
    ("function", "symbol-method"),
    ("interface", "symbol-interface"),
    ("macro", "symbol-misc"),
    ("module", "symbol-namespace"),
    ("namespace", "symbol-namespace"),
    ("section", "symbol-key"),
    ("struct", "symbol-structure"),
    ("trait", "symbol-interface"),
    ("type", "symbol-class"),
];
const OTHER_ICON: &str = "symbol-misc";

// ========================================================================
// Data Structures
// ========================================================================

/// The definitions of a project.
pub(in crate::window) struct SymbolSource {
    root: PathBuf,
    /// The symbols, by row, filled by the indexing thread.
    symbols: Arc<Mutex<Vec<Symbol>>>,
}

// ========================================================================
// SymbolSource
// ========================================================================

impl SymbolSource {
    /// The definitions of the project at `root`.
    pub(in crate::window) fn new(root: PathBuf) -> Self {
        Self {
            root,
            symbols: Arc::default(),
        }
    }

    /// Where the symbol of `row` is, to go to.
    fn place(&self, row: RowKey) -> Option<OpenTarget> {
        let symbols = self.symbols.lock().unwrap_or_else(PoisonError::into_inner);
        let symbol = symbols.get(usize::try_from(row.0).ok()?)?;
        Some(OpenTarget {
            column: Some(symbol.column),
            line: Some(symbol.line),
            path: symbol.path.clone(),
        })
    }
}

impl Source<WindowOutcome, Preview> for SymbolSource {
    fn id(&self) -> &'static str {
        SYMBOLS_PICKER
    }

    fn shows_icons(&self) -> bool {
        true
    }

    fn title(&self) -> String {
        format!("Symbols in {}", abbreviate_home(&self.root))
    }

    fn name(&self) -> String {
        SYMBOLS_NAME.to_string()
    }

    fn placeholder(&self) -> String {
        "Symbol name".to_string()
    }

    fn matching(&self) -> Matching {
        Matching::Words(MatchOn::LABEL)
    }

    fn resume(&self) -> Resume {
        Resume::Reread
    }

    fn preview_kind(&self) -> PreviewKind {
        PreviewKind::Panel
    }

    /// Read the project's definitions on a thread of their own, a batch of
    /// rows a file.
    fn feed(&mut self, _query: &str) -> Feed {
        let (send, batches) = mpsc::channel();
        let (root, kept) = (self.root.clone(), Arc::clone(&self.symbols));
        kept.lock().unwrap_or_else(PoisonError::into_inner).clear();
        let spawned = thread::Builder::new()
            .name(THREAD_NAME.to_string())
            .spawn(move || index_into(&root, &kept, &send));
        match spawned {
            Ok(_) => Feed::Stream(batches),
            Err(_) => Feed::Failed(NO_FILES.to_string()),
        }
    }

    fn actions(&self, _row: RowKey) -> Vec<Action> {
        vec![
            Action {
                button: None,
                id: OPEN,
                title: "Go to Symbol".to_string(),
            },
            Action {
                button: None,
                id: OPEN_BESIDE,
                title: "Go to Symbol Beside".to_string(),
            },
        ]
    }

    fn run(&mut self, action: ActionId, row: RowKey, _query: &str) -> Option<WindowOutcome> {
        let target = self.place(row)?;
        match action {
            OPEN_BESIDE => Some(WindowOutcome::OpenFileBeside(target)),
            _ => Some(WindowOutcome::OpenFile(target)),
        }
    }

    fn preview(&self, row: RowKey) -> Option<Preview> {
        let place = self.place(row)?;
        Some(Preview::File(FilePreview {
            column: place.column,
            line: place.line.unwrap_or(1),
            path: place.path,
        }))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Reads the definitions of the project at `root` into `kept`, sending
/// each file's as a batch of rows keyed by their places in it, the last
/// batch done.
fn index_into(root: &std::path::Path, kept: &Mutex<Vec<Symbol>>, send: &mpsc::Sender<Batch>) {
    let index = Index::of(root);
    let mut open = true;
    let listed = index.each_file(|symbols| {
        if !open {
            return;
        }
        let rows = {
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            let first = kept.len();
            let rows = symbols
                .iter()
                .enumerate()
                .map(|(n, symbol)| symbol_row(RowKey((first + n) as u64), root, symbol))
                .collect();
            kept.extend(symbols);
            rows
        };
        open = send
            .send(Batch {
                rows,
                ..Batch::default()
            })
            .is_ok();
        wake_window();
    });
    let _ = send.send(Batch {
        done: true,
        error: listed.is_none().then(|| NO_FILES.to_string()),
        ..Batch::default()
    });
    wake_window();
}

/// A symbol's row: its name, its kind and where it is after it, with its
/// kind's icon.
fn symbol_row(key: RowKey, root: &std::path::Path, symbol: &Symbol) -> Row {
    let path = symbol.path.strip_prefix(root).unwrap_or(&symbol.path);
    let icon = KIND_ICONS
        .iter()
        .find(|(kind, _)| *kind == symbol.kind)
        .map_or(OTHER_ICON, |(_, icon)| *icon);
    Row::new(key, &symbol.name)
        .with_description(format!(
            "{}  {}:{}",
            symbol.kind,
            path.display(),
            symbol.line
        ))
        .with_icon_kind(IconKind::Symbol { name: icon })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_project_s_definitions_are_streamed_ending_done() {
        let root = std::env::temp_dir().join(format!("winter-symbols-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).expect("made");
        std::fs::write(root.join("src/lib.rs"), "pub struct Board;\nfn draw() {}\n")
            .expect("written");
        let init = winter_base::process::command("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status();
        assert!(init.is_ok_and(|status| status.success()), "git init");
        let mut source = SymbolSource::new(root.clone());
        let Feed::Stream(batches) = source.feed("") else {
            panic!("a stream");
        };
        let batches: Vec<Batch> = batches.iter().collect();
        assert!(
            batches
                .last()
                .is_some_and(|batch| batch.done && batch.error.is_none())
        );
        let rows: Vec<&Row> = batches.iter().flat_map(|batch| &batch.rows).collect();
        let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
        assert_eq!(labels, ["Board", "draw"]);
        assert_eq!(rows[0].description, "type  src/lib.rs:1");
        let place = source.place(rows[1].key).expect("a place");
        assert_eq!((place.line, place.column), (Some(2), Some(4)));
        let _ = std::fs::remove_dir_all(&root);
    }
}

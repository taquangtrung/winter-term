//! The settings the text editor follows, handed to it before each paint by
//! whatever keeps them (the app's `settings.darl`), so the editor needs
//! nothing of how they are read. Their defaults are the built-in settings',
//! written again here for an editor no host has handed settings to yet; the
//! app's tests hold the two to the same values.

use std::collections::BTreeMap;
use std::time::Duration;

use winter_ext_api::InlineOffer;
use winter_lsp::ServerId;
use winter_model::paint::{MarkLook, MarkupMarkers, WrapIndent};

// ========================================================================
// Constants
// ========================================================================

/// How long typing pauses before the completion popup opens by itself, and
/// how long a word is first, as the built-in settings have them.
const COMPLETION_DELAY: Duration = Duration::from_millis(300);
const COMPLETION_MIN_CHARS: usize = 3;

/// The folder in Winter's state the local history keeps its copies in.
const HISTORY_DIR: &str = "history";

// ========================================================================
// Data Structures
// ========================================================================

/// Everything the text editor takes from the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditorSettings {
    /// How the bracket at the cursor and the one matching it are drawn.
    pub bracket_look: MarkLook,
    /// How completion behaves.
    pub completion: CompletionConfig,
    /// Whether a save asks the language server serving the file to format
    /// it first.
    pub format_on_save: bool,
    /// Where each save keeps a copy of the file (see the local history), or
    /// `None` to keep none.
    pub history_dir: Option<std::path::PathBuf>,
    /// How the other uses of the word under the cursor are drawn.
    pub occurrence_look: MarkLook,
    /// Whether a faint line marks each level of a line's indentation.
    pub indent_guides: bool,
    /// The extensions' inline sources, in the order they are asked, each
    /// as it stands now.
    pub inline: Vec<InlineOffered>,
    /// Whose keys work while typing: in Insert mode and in the editor's
    /// prompts.
    pub insert_mode_keys: InsertModeKeys,
    /// The language each file extension settings add is written in, for a
    /// language the editor does not know by its files.
    pub languages: BTreeMap<String, String>,
    /// Whether `h`, `l`, the arrows, and `~` go on to the next line at a
    /// line's ends: the window's `line-crossing-char-motions`.
    pub line_crossing_char_motions: bool,
    /// Whether `/` and `?` find the text as typed rather than a regular
    /// expression: the window's `editor-literal-search`.
    pub literal_search: bool,
    /// When markup's markers hide.
    pub markup_markers: MarkupMarkers,
    /// The keywords colored as todos: in comments in code, and anywhere in
    /// Markdown's prose.
    pub todo_keywords: Vec<String>,
    /// The extensions' completion back-ends, for the languages that name
    /// them among their back-ends.
    pub completers: Vec<crate::ExtensionCompleter>,
    /// How many rows the view keeps between the cursor and its top and
    /// bottom edges: the window's `scroll-margin`.
    pub scroll_margin: usize,
    /// The folder of the user's snippets, a folder a language beside
    /// `settings.darl`, or `None` for none.
    pub snippets_dir: Option<std::path::PathBuf>,
    /// Whether `j` and `k` go by screen rows through a wrapped line, and
    /// `gj` and `gk` by lines: the window's `display-line-motions`.
    pub display_line_motions: bool,
    /// How far the rows a wrapped line continues on are indented.
    pub wrap_indent: WrapIndent,
    /// Whether a wrapped line breaks at the last word that fits, rather
    /// than after the last character.
    pub wrap_words: bool,
}

/// An extension's inline source as the window says it stands: what it
/// offers, and the servers of its extension, which are handed the
/// documents before it is asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineOffered {
    /// Its full id.
    pub id: String,
    /// What it offers now.
    pub offer: InlineOffer,
    /// Its extension's servers running.
    pub servers: Vec<ServerId>,
    /// What the status bar and notices call it.
    pub title: String,
}

/// How the text editor completes what is typed.
#[derive(Clone, Debug, PartialEq)]
pub struct CompletionConfig {
    /// Whether the popup opens by itself while a word is typed, once it is
    /// [`Self::min_chars`] long, rather than only on `C-SPC`.
    pub auto: bool,
    /// The back-ends each language asks, in order, by the name settings give
    /// the language; a language not named asks its defaults.
    pub backends: BTreeMap<String, Vec<String>>,
    /// How long typing pauses before the popup opens by itself, so it does
    /// not flicker up under every word typed straight through. `C-SPC`
    /// opens it at once, and an open popup narrows at once.
    pub delay: Duration,
    /// How long a word is before the popup opens by itself.
    pub min_chars: usize,
}

/// Whose keys the text editor answers to while typing, in Insert mode and
/// in its prompts; Normal mode is Vim's either way.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InsertModeKeys {
    /// Emacs's: `C-a` and `C-e` go to the line's ends, `C-k` kills to its
    /// end, `C-y` yanks.
    #[default]
    Emacs,
    /// Vim's: `C-o` runs one Normal mode command, `C-t` and `C-d` indent,
    /// `C-n` and `C-p` complete.
    Vim,
}

// ========================================================================
// CompletionConfig
// ========================================================================

/// Completion as the built-in settings set it.
impl Default for CompletionConfig {
    fn default() -> Self {
        Self {
            auto: true,
            backends: BTreeMap::new(),
            delay: COMPLETION_DELAY,
            min_chars: COMPLETION_MIN_CHARS,
        }
    }
}

// ========================================================================
// InsertModeKeys
// ========================================================================

impl InsertModeKeys {
    /// The keys `settings.darl` names: `"vim"`, else Emacs's.
    pub fn from_value(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "vim" => Self::Vim,
            _ => Self::Emacs,
        }
    }

    /// What `settings.darl` calls these keys.
    pub fn as_value(self) -> &'static str {
        match self {
            Self::Emacs => "emacs",
            Self::Vim => "vim",
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Where the local history keeps its copies unless settings say otherwise.
pub fn history_dir() -> Option<std::path::PathBuf> {
    winter_base::paths::state_file(HISTORY_DIR)
}

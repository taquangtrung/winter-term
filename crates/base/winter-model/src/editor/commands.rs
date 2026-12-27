//! The names of the commands editors take from the palette and the keymap.

// ========================================================================
// Constants
// ========================================================================

/// The editor command name that toggles token / scope inspection.
pub const SHOW_SCOPES: &str = "show_scopes";

/// The editor command name that puts token / scope inspection away, for
/// the window dismissing it: an Escape sent instead could also leave a mode
/// or drop a selection.
pub const HIDE_SCOPES: &str = "hide_scopes";

/// The editor command name that shows where the cursor's line of LaTeX was
/// set in the PDF built from it (SyncTeX forward).
pub const SYNCTEX_FORWARD: &str = "show_in_pdf";

/// The same, the PDF shown in the other pane.
pub const SYNCTEX_FORWARD_BESIDE: &str = "show_in_pdf_in_other_pane";

/// The PDF viewer command name that goes back to the LaTeX source of the spot
/// under the cursor or reading line (SyncTeX backward).
pub const SYNCTEX_BACKWARD: &str = "go_to_latex_source";

/// The editor command name that writes every file being edited to disk,
/// what a build asks for before it starts.
pub const SAVE_ALL: &str = "save_all";

/// The window command that writes the focused file through `sudo`, what the
/// text editor asks for when this user may not write it.
pub const SAVE_AS_ROOT: &str = "save_as_root";

/// The text editor's command that steps to the next merge conflict.
pub const MERGE_NEXT: &str = "next_conflict";

/// The text editor's command that steps back to the previous merge conflict.
pub const MERGE_PREV: &str = "prev_conflict";

/// The text editor's command that offers what of the merge conflict under
/// the cursor to keep.
pub const MERGE_RESOLVE: &str = "resolve_conflict";

// The text editor's language server commands.

/// Go to where the name under the cursor is defined.
pub const LSP_DEFINITION: &str = "go_to_definition";

/// Go to where it is declared.
pub const LSP_DECLARATION: &str = "go_to_declaration";

/// Go to where its type is defined.
pub const LSP_TYPE_DEFINITION: &str = "go_to_type_definition";

/// Go to what implements it.
pub const LSP_IMPLEMENTATION: &str = "go_to_implementation";

/// List every place it is used.
pub const LSP_REFERENCES: &str = "find_references";

/// Show where the name is defined in a card, without going there.
pub const LSP_PEEK_DEFINITION: &str = "peek_definition";

/// Show every place the name is used in a card, stepped through.
pub const LSP_PEEK_REFERENCES: &str = "peek_references";

/// Have the debugger stop at the cursor's line, or no more.
pub const TOGGLE_BREAKPOINT: &str = "toggle_breakpoint";

/// Show what the name at the cursor holds, of a program stopped.
pub const SHOW_VALUE: &str = "show_value";

/// Say what it is, and the problems found there.
pub const LSP_HOVER: &str = "show_hover";

/// Show the signature of the call being typed.
pub const LSP_SIGNATURE: &str = "show_signature";

/// Rename it everywhere.
pub const LSP_RENAME: &str = "rename_symbol";

/// Offer the fixes and refactorings there.
pub const LSP_CODE_ACTION: &str = "quick_fix";

/// Format the file.
pub const LSP_FORMAT: &str = "format_document";

/// Back to where the last jump left from.
pub const NAVIGATE_BACK: &str = "navigate_back";

/// Forward again, after going back.
pub const NAVIGATE_FORWARD: &str = "navigate_forward";

/// Pick a citation from the project's bibliographies and insert it.
pub const LATEX_FIND_CITATION: &str = "find_citation";

/// Read the file again from disk, over its unsaved edits.
pub const FILE_REVERT: &str = "revert_file";

/// Toggle the executable permission bits on the selected entry (+x/-x).
pub const TOGGLE_EXECUTABLE: &str = "toggle_executable";

/// Show or hide the hidden entries of a directory listing (`.`).
pub const TOGGLE_HIDDEN: &str = "toggle_hidden";

/// Extract archive or compress in place.
pub const ARCHIVE_EXTRACT: &str = "extract_or_compress";

/// Compress selected items to an archive.
pub const ARCHIVE_COMPRESS: &str = "compress_to_archive";

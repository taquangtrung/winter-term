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

/// The text editor's command that steps to the next merge conflict.
pub const MERGE_NEXT: &str = "next_conflict";

/// The text editor's command that steps back to the previous merge conflict.
pub const MERGE_PREV: &str = "prev_conflict";

/// The text editor's command that offers what of the merge conflict under
/// the cursor to keep.
pub const MERGE_RESOLVE: &str = "resolve_conflict";

/// The text editor's command that compares the buffer with the file on disk
/// it was read from.
pub const DIFF_DISK: &str = "compare_with_disk";

/// The text editor's command that compares the buffer with the clipboard.
pub const DIFF_CLIPBOARD: &str = "compare_with_clipboard";

/// The text editor's command that compares the buffer with another one open.
pub const DIFF_BUFFER: &str = "compare_with_buffer";

/// The text editor's commands for writing Markdown and LaTeX, by the name
/// its `run_command` knows each by.
pub const WRITING_COMMANDS: &[&str] = &[
    TOGGLE_BOLD,
    TOGGLE_ITALIC,
    TOGGLE_CODE,
    TOGGLE_MATH,
    TOGGLE_STRIKETHROUGH,
    INSERT_LINK,
    WORD_COUNT,
    NEXT_HEADING,
    PREV_HEADING,
    PROMOTE_HEADING,
    DEMOTE_HEADING,
    "promote_subtree",
    "demote_subtree",
    TOGGLE_MARKDOWN_TASK,
    RENUMBER_LIST,
    "start_environment",
    "rename_environment",
    "toggle_display_math",
    "extract_to_newcommand",
    TOGGLE_LATEX_EMPH,
    TOGGLE_LATEX_SANS,
    TOGGLE_LATEX_SMALL_CAPS,
];

/// Wrap the selection, or the word at the cursor, in the file's markup for
/// bold, or unwrap the run of bold the cursor is in.
pub const TOGGLE_BOLD: &str = "toggle_bold";

/// [`TOGGLE_BOLD`] for italic.
pub const TOGGLE_ITALIC: &str = "toggle_italic";

/// [`TOGGLE_BOLD`] for inline code.
pub const TOGGLE_CODE: &str = "toggle_code";

/// [`TOGGLE_BOLD`] for inline math.
pub const TOGGLE_MATH: &str = "toggle_math";

/// [`TOGGLE_BOLD`] for strikethrough.
pub const TOGGLE_STRIKETHROUGH: &str = "toggle_strikethrough";

/// Make the selection, or the word at the cursor, a link in the file's
/// markup.
pub const INSERT_LINK: &str = "insert_link";

/// Say how many words of prose the selection, or the file, holds.
pub const WORD_COUNT: &str = "word_count";

/// Step to the next Markdown heading.
pub const NEXT_HEADING: &str = "next_heading";

/// Step to the previous Markdown heading.
pub const PREV_HEADING: &str = "prev_heading";

/// Raise the Markdown heading or list item on the cursor's line.
pub const PROMOTE_HEADING: &str = "promote_heading";

/// Lower the Markdown heading or list item on the cursor's line.
pub const DEMOTE_HEADING: &str = "demote_heading";

/// Tick or untick the Markdown task box on the cursor's line.
pub const TOGGLE_MARKDOWN_TASK: &str = "toggle_markdown_task";

/// Number the Markdown list the cursor is in again.
pub const RENUMBER_LIST: &str = "renumber_list";

/// [`TOGGLE_BOLD`] for LaTeX's emphasis.
pub const TOGGLE_LATEX_EMPH: &str = "toggle_latex_emph";

/// [`TOGGLE_BOLD`] for LaTeX's sans-serif face.
pub const TOGGLE_LATEX_SANS: &str = "toggle_latex_sans";

/// [`TOGGLE_BOLD`] for LaTeX's small capitals.
pub const TOGGLE_LATEX_SMALL_CAPS: &str = "toggle_latex_small_caps";

/// The text editor's command that copies the selected lines, or the whole
/// file, as rich text in the theme's syntax colors.
pub const COPY_RICH: &str = "copy_rich_text";

/// The text editor's command that sends the selection, or the cursor's
/// line, to the terminal beside it, to run.
pub const SEND_TO_TERMINAL: &str = "send_to_terminal";

/// The text editor's command for interactive query replace (`M-%`).
pub const QUERY_REPLACE: &str = "query_replace";

/// The text editor's command that grows the selection to the next piece
/// of code holding it.
pub const EXPAND_SELECTION: &str = "expand_selection";

/// The text editor's command that gives the selection's last growth back.
pub const SHRINK_SELECTION: &str = "shrink_selection";

/// The text editor's command that stops pinning what the top of the view
/// is inside over it, or starts again.
pub const TOGGLE_STICKY_SCROLL: &str = "toggle_sticky_scroll";

/// The text editor's command that lists what can be done with the thing at
/// the cursor: an address, a path, a commit, a name.
pub const ACT_AT_POINT: &str = "act_at_cursor";

/// The text editor's command that offers the undo tree's other branches.
pub const UNDO_BRANCHES: &str = "restore_undone_branch";

/// The text editor's command that hides its inlay hints, or shows them.
pub const TOGGLE_INLAY_HINTS: &str = "toggle_inlay_hints";

/// The text editor's command that turns its color swatches off or on.
pub const TOGGLE_SWATCHES: &str = "toggle_swatches";

// The text editor's language server commands, which the palette hands it
// by these names.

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

/// Every language server command the text editor runs by name.
pub const LSP_COMMANDS: &[&str] = &[
    LSP_DEFINITION,
    LSP_DECLARATION,
    LSP_TYPE_DEFINITION,
    LSP_IMPLEMENTATION,
    LSP_REFERENCES,
    LSP_PEEK_DEFINITION,
    LSP_PEEK_REFERENCES,
    LSP_HOVER,
    LSP_SIGNATURE,
    LSP_RENAME,
    LSP_CODE_ACTION,
    LSP_FORMAT,
    NAVIGATE_BACK,
    NAVIGATE_FORWARD,
];

// The text editor's problem commands, over what every back-end found
// wrong (a language server, a build, a spell check), which the palette hands
// it by these names.

/// On to the next problem in the file.
pub const PROBLEM_NEXT_IN_FILE: &str = "next_problem_in_file";

/// Back to the problem before, in the file.
pub const PROBLEM_PREV_IN_FILE: &str = "prev_problem_in_file";

/// To the first problem in the project, an error first.
pub const PROBLEM_FIRST: &str = "first_problem";

/// On to the next problem in the project.
pub const PROBLEM_NEXT: &str = "next_problem";

/// Back to the problem before, in the project.
pub const PROBLEM_PREV: &str = "prev_problem";

/// To the first error in the project.
pub const PROBLEM_FIRST_ERROR: &str = "first_error";

/// On to the next error in the project.
pub const PROBLEM_NEXT_ERROR: &str = "next_error";

/// Back to the error before, in the project.
pub const PROBLEM_PREV_ERROR: &str = "prev_error";

/// To the first writing issue in the project.
pub const PROBLEM_FIRST_WRITING: &str = "first_writing_issue";

/// On to the next writing issue in the project.
pub const PROBLEM_NEXT_WRITING: &str = "next_writing_issue";

/// Back to the writing issue before, in the project.
pub const PROBLEM_PREV_WRITING: &str = "prev_writing_issue";

/// List every problem in the project.
pub const PROBLEM_LIST: &str = "list_problems";

/// Every problem command the text editor runs by name.
pub const PROBLEM_COMMANDS: &[&str] = &[
    PROBLEM_NEXT_IN_FILE,
    PROBLEM_PREV_IN_FILE,
    PROBLEM_FIRST,
    PROBLEM_NEXT,
    PROBLEM_PREV,
    PROBLEM_FIRST_ERROR,
    PROBLEM_NEXT_ERROR,
    PROBLEM_PREV_ERROR,
    PROBLEM_FIRST_WRITING,
    PROBLEM_NEXT_WRITING,
    PROBLEM_PREV_WRITING,
    PROBLEM_LIST,
];

/// Change every occurrence of the word under the cursor at once.
pub const EDITOR_CHANGE_OCCURRENCES: &str = "change_occurrences";

/// Expand the word before the cursor (Hippie Expand / dabbrev-expand).
pub const EDITOR_EXPAND_WORD: &str = "expand_word";

/// Light the occurrences of the word under the cursor, or stop.
pub const TOGGLE_OCCURRENCE_HIGHLIGHTS: &str = "toggle_occurrence_highlights";

/// On to the next occurrence of the word under the cursor.
pub const EDITOR_NEXT_OCCURRENCE: &str = "next_occurrence";

/// Light every occurrence of the selection, or the word under the cursor, in
/// a color of its own.
pub const EDITOR_HIGHLIGHT_TEXT: &str = "highlight_text";

/// Put out the highlight under the cursor.
pub const EDITOR_HIGHLIGHT_DELETE: &str = "delete_highlight";

/// Put out every highlight in the file.
pub const EDITOR_HIGHLIGHT_DELETE_ALL: &str = "delete_all_highlights";

/// Back to the occurrence before.
pub const EDITOR_PREV_OCCURRENCE: &str = "prev_occurrence";

/// To the start of the function or module the cursor is in.
pub const EDITOR_DEFINITION_START: &str = "start_of_function";

/// To its end.
pub const EDITOR_DEFINITION_END: &str = "end_of_function";

/// Select the function or module the cursor is in.
pub const EDITOR_SELECT_DEFINITION: &str = "select_function";

/// On to the next block the indentation makes, as a fold.
pub const EDITOR_NEXT_FOLD: &str = "next_fold";

/// Back to the block before.
pub const EDITOR_PREV_FOLD: &str = "prev_fold";

/// Compare the buffer with another file, in the diff tool.
pub const DIFF_FILE: &str = "compare_with_file";

/// Compare the buffer with a revision git has of its file.
pub const DIFF_REVISION: &str = "compare_with_revision";

/// Compare the buffer with two other files at once.
pub const DIFF_FILES: &str = "compare_with_two_files";

/// Merge another file into the buffer, in the diff tool.
pub const MERGE_FILE: &str = "merge_file";

/// Resolve the buffer's merge conflicts in a 3-way merge.
pub const MERGE_CONFLICTS_3WAY: &str = "resolve_conflicts_3way";

/// Insert a math or Greek symbol picked from a list.
pub const WRITING_INSERT_SYMBOL: &str = "insert_symbol";

/// Look the word under the cursor up in the dictionary.
pub const DICTIONARY_LOOKUP: &str = "look_up_word";

/// Pick a citation from the project's bibliographies and insert it.
pub const LATEX_FIND_CITATION: &str = "find_citation";

/// Sort a BibTeX file's entries by citation key, A to Z.
pub const BIBTEX_SORT_KEY_ASC: &str = "sort_entries_by_key_asc";

/// Sort them by citation key, Z to A.
pub const BIBTEX_SORT_KEY_DESC: &str = "sort_entries_by_key_desc";

/// Sort them by year, the earliest first.
pub const BIBTEX_SORT_YEAR_ASC: &str = "sort_entries_by_year_asc";

/// Sort them by year, the latest first.
pub const BIBTEX_SORT_YEAR_DESC: &str = "sort_entries_by_year_desc";

/// Put the cursor's line in the middle of the pane, then at its top, then its bottom.
pub const EDITOR_RECENTER: &str = "recenter_line";

/// Light the cursor's line for a moment.
pub const EDITOR_FLASH_LINE: &str = "flash_line";

/// Go to a character offset from the file's start.
pub const EDITOR_GOTO_OFFSET: &str = "navigate_to_offset";

/// Say the character offset the cursor is at.
pub const EDITOR_SHOW_OFFSET: &str = "display_offset";

/// Delete the whole line under the cursor, or the selection.
pub const EDITOR_DELETE_LINE: &str = "delete_line";

/// Sort the selected lines (or whole file) alphabetically A to Z.
pub const EDITOR_SORT_LINES_ASC: &str = "sort_lines_asc";

/// Sort the selected lines (or whole file) alphabetically Z to A.
pub const EDITOR_SORT_LINES_DESC: &str = "sort_lines_desc";

/// Remove duplicate lines from the selection (or whole file), keeping the first occurrence.
pub const EDITOR_DEDUPE_LINES: &str = "deduplicate_lines";

/// Reverse the order of the selected lines (or whole file).
pub const EDITOR_REVERSE_LINES: &str = "reverse_lines";

/// Open git blame for the current file.
pub const EDITOR_GIT_BLAME: &str = "blame_file";

/// Jump directly to a character or 2-char pattern in the buffer (Hop / Avy).
pub const EDITOR_JUMP_CHAR: &str = "navigate_to_char";

/// List the copies of the file its saves kept, to compare one with it.
pub const FILE_HISTORY: &str = "local_history";

/// Read the file again from disk, over its unsaved edits.
pub const FILE_REVERT: &str = "revert_file";

/// Add a cursor at the next occurrence of the word under the cursor, or of
/// the selection, after the cursor added last.
pub const CURSOR_ADD_NEXT: &str = "add_cursor_at_next";

/// Add a cursor at every occurrence of the word under the cursor, or of the
/// selection.
pub const CURSOR_ADD_ALL: &str = "add_cursors_at_all";

/// Add a cursor on the line below the lowest one, in its column.
pub const CURSOR_ADD_BELOW: &str = "add_cursor_below";

/// Add a cursor on the line above the highest one, in its column.
pub const CURSOR_ADD_ABOVE: &str = "add_cursor_above";

/// Move the cursor added last on to the occurrence after it.
pub const CURSOR_SKIP: &str = "skip_to_next_occurrence";

/// Take away the cursor added last.
pub const CURSOR_REMOVE_LAST: &str = "remove_last_cursor";

/// Take away every cursor but the main one.
pub const CURSOR_CLEAR: &str = "keep_main_cursor";

/// Step to the previous location where text was modified in the current buffer (`g;`).
pub const CHANGE_LIST_OLDER: &str = "older_change";

/// Step forward to the next location where text was modified (`g,`).
pub const CHANGE_LIST_NEWER: &str = "newer_change";

/// Swap the words adjacent to or around the cursor (`M-t` / `C-M-t`).
pub const TRANSPOSE_WORDS: &str = "swap_words";

/// Swap the current line with the line above it (`C-x C-t`).
pub const TRANSPOSE_LINES: &str = "swap_lines";

/// Uppercase the word under the cursor and advance to the next word (`M-u`).
pub const UPPERCASE_WORD: &str = "uppercase_word";

/// Lowercase the word under the cursor and advance to the next word (`M-o`).
pub const LOWERCASE_WORD: &str = "lowercase_word";

/// Capitalize the word under the cursor and advance to the next word (`M-c`).
pub const CAPITALIZE_WORD: &str = "capitalize_word";

/// Toggle the paragraph under the cursor between wrapped and single line (`C-M-w`).
pub const TOGGLE_WRAP_PARAGRAPH: &str = "wrap_or_join_paragraph";

/// Select the paragraph under the cursor (`M-i`).
pub const SELECT_PARAGRAPH: &str = "select_paragraph";

/// Jump to the next balanced expression (`C-M-f`).
pub const SEXP_NEXT: &str = "next_sexp";

/// Jump to the previous balanced expression (`C-M-b`).
pub const SEXP_PREV: &str = "prev_sexp";

/// Jump out of current enclosing brackets backward (`C-M-u`).
pub const SEXP_UP_BACKWARD: &str = "up_sexp_backward";

/// Jump out of current enclosing brackets forward (`C-M-e`).
pub const SEXP_UP_FORWARD: &str = "up_sexp_forward";

/// Jump into inner child bracket pair forward (`C-M-d`).
pub const SEXP_DOWN_FORWARD: &str = "down_sexp";

/// Slurp the next sibling expression into current enclosing brackets (`C-S-0`).
pub const SEXP_SLURP_FORWARD: &str = "slurp_forward";

/// Slurp the previous sibling expression into current enclosing brackets (`C-S-9`).
pub const SEXP_SLURP_BACKWARD: &str = "slurp_backward";

/// Barf the last child expression out of current enclosing brackets (`C-S--`).
pub const SEXP_BARF_FORWARD: &str = "barf_forward";

/// Barf the first child expression out of current enclosing brackets (`C-S-=`).
pub const SEXP_BARF_BACKWARD: &str = "barf_backward";

/// Unwrap enclosing brackets around current expression (`M--`).
pub const SEXP_SPLICE: &str = "splice_sexp";

/// Raise current expression, replacing enclosing brackets with it (`M-r`).
pub const SEXP_RAISE: &str = "raise_sexp";

/// Collapse contiguous whitespace to 1 space or delete if already 1 space (`M-SPC`).
pub const ONE_SPACE_OR_EMPTY: &str = "one_space_or_none";

/// Delete the word forward from the cursor (`M-d`).
pub const DELETE_WORD_FORWARD: &str = "delete_word_forward";

/// Toggle the executable permission bits on the selected entry (+x/-x).
pub const TOGGLE_EXECUTABLE: &str = "toggle_executable";

/// Show or hide the hidden entries of a directory listing (`.`).
pub const TOGGLE_HIDDEN: &str = "toggle_hidden";

/// Extract archive or compress in place.
pub const ARCHIVE_EXTRACT: &str = "extract_or_compress";

/// Compress selected items to an archive.
pub const ARCHIVE_COMPRESS: &str = "compress_to_archive";

/// The commands the palette hands to the editor in front by the name its
/// `run_command` knows them by: what only the text being edited can do.
pub const FORWARDED_COMMANDS: &[&str] = &[
    EDITOR_DELETE_LINE,
    EDITOR_SORT_LINES_ASC,
    EDITOR_SORT_LINES_DESC,
    EDITOR_DEDUPE_LINES,
    EDITOR_REVERSE_LINES,
    EDITOR_GIT_BLAME,
    EDITOR_JUMP_CHAR,
    CHANGE_LIST_OLDER,
    CHANGE_LIST_NEWER,
    TRANSPOSE_WORDS,
    TRANSPOSE_LINES,
    ONE_SPACE_OR_EMPTY,
    DELETE_WORD_FORWARD,
    UPPERCASE_WORD,
    LOWERCASE_WORD,
    CAPITALIZE_WORD,
    TOGGLE_WRAP_PARAGRAPH,
    SELECT_PARAGRAPH,
    SEXP_NEXT,
    SEXP_PREV,
    SEXP_UP_BACKWARD,
    SEXP_UP_FORWARD,
    SEXP_DOWN_FORWARD,
    SEXP_SLURP_FORWARD,
    SEXP_SLURP_BACKWARD,
    SEXP_BARF_FORWARD,
    SEXP_BARF_BACKWARD,
    SEXP_SPLICE,
    SEXP_RAISE,
    TOGGLE_EXECUTABLE,
    TOGGLE_HIDDEN,
    ARCHIVE_EXTRACT,
    ARCHIVE_COMPRESS,
    EDITOR_RECENTER,
    QUERY_REPLACE,
    EDITOR_FLASH_LINE,
    EDITOR_GOTO_OFFSET,
    EDITOR_SHOW_OFFSET,
    FILE_HISTORY,
    FILE_REVERT,
    CURSOR_ADD_NEXT,
    CURSOR_ADD_ALL,
    CURSOR_ADD_BELOW,
    CURSOR_ADD_ABOVE,
    CURSOR_SKIP,
    CURSOR_REMOVE_LAST,
    CURSOR_CLEAR,
    WRITING_INSERT_SYMBOL,
    LATEX_FIND_CITATION,
    DICTIONARY_LOOKUP,
    BIBTEX_SORT_KEY_ASC,
    BIBTEX_SORT_KEY_DESC,
    BIBTEX_SORT_YEAR_ASC,
    BIBTEX_SORT_YEAR_DESC,
    DIFF_FILE,
    DIFF_REVISION,
    DIFF_FILES,
    MERGE_FILE,
    MERGE_CONFLICTS_3WAY,
    EDITOR_CHANGE_OCCURRENCES,
    EDITOR_EXPAND_WORD,
    TOGGLE_OCCURRENCE_HIGHLIGHTS,
    EDITOR_NEXT_OCCURRENCE,
    EDITOR_PREV_OCCURRENCE,
    EDITOR_HIGHLIGHT_TEXT,
    EDITOR_HIGHLIGHT_DELETE,
    EDITOR_HIGHLIGHT_DELETE_ALL,
    EDITOR_DEFINITION_START,
    EDITOR_DEFINITION_END,
    EDITOR_SELECT_DEFINITION,
    EDITOR_NEXT_FOLD,
    EDITOR_PREV_FOLD,
    COPY_RICH,
    TOGGLE_SWATCHES,
    TOGGLE_INLAY_HINTS,
    SEND_TO_TERMINAL,
    UNDO_BRANCHES,
    ACT_AT_POINT,
    EXPAND_SELECTION,
    SHRINK_SELECTION,
    TOGGLE_STICKY_SCROLL,
    MERGE_NEXT,
    MERGE_PREV,
    MERGE_RESOLVE,
    DIFF_DISK,
    DIFF_CLIPBOARD,
    DIFF_BUFFER,
];

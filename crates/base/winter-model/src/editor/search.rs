//! Searching an editor's rows, and the jumps a search or a link lands on.

use std::path::PathBuf;

pub use crate::search::{SearchReport, match_spans};

use crate::paint::{IconKind, Place, StyleRun, uncovered_rows};

// ========================================================================
// Data Structures
// ========================================================================

/// One place the jump list can go: a line, a row, an entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JumpTarget {
    /// How far it is set in below the shallowest place: an outline entry's
    /// nesting, nought for a list without any.
    pub depth: usize,
    /// What a language server says of it that its label does not: a
    /// symbol's type, drawn dim at its row's right. `None` for nothing.
    pub detail: Option<String>,
    /// What the place is, drawn before its label: a listing's file or folder.
    /// `None` for a line of text, which is not a thing with a type.
    pub icon: Option<IconKind>,
    /// How the list shows it.
    pub label: String,
    /// The editor's own index for it, as a [`JumpStep`] names it.
    pub target: usize,
}

/// What an editor could color of the jump targets a list shows: the syntax
/// colors of each target's text past its line number.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TargetStyles {
    /// Whether some targets asked for were not reached in the time given,
    /// so asking again (the next frame) colors more of them.
    pub pending: bool,
    /// The targets colored, in no particular order.
    pub styles: Vec<TargetStyle>,
}

/// One jump target's colors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetStyle {
    /// The colors of its text past its line number, as runs.
    pub runs: Vec<StyleRun>,
    /// The target, as [`JumpTarget::target`] names it.
    pub target: usize,
}

/// One step through the jump list or an outline, offered to the editor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JumpStep {
    /// The jump called off: back to where it started.
    Cancel,
    /// The move to the target made for good, where it started kept as the
    /// place to jump back to.
    Confirm(usize),
    /// The target shown while the list is still being gone through.
    Preview(JumpPreview),
}

/// A target shown while a live picker docked over the pane's foot is gone
/// through: where to go, and how much of the pane the picker hides.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JumpPreview {
    /// The screen rows the picker covers at the pane's foot, or `None`
    /// before it is drawn.
    pub covered: Option<usize>,
    /// The editor's own index for the place, as [`JumpTarget::target`]
    /// names it.
    pub target: usize,
}

/// A search over a directory tree for the lines holding one of a list of
/// words whole, in its own case: what a list of comment keywords means.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRequest {
    /// Where the walk starts.
    pub root: PathBuf,
    /// The words, one of which each line reported holds.
    pub words: Vec<String>,
    /// Whether only the lines holding a word as a todo are reported: in a
    /// comment, its first word or marked with `:` or `(`, the hit's column
    /// on it.
    pub todos: bool,
}

/// What a search found: every matching line of the files it read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchResult {
    /// The matching lines, in the order the walk found them.
    pub hits: Vec<SearchHit>,
    /// How many files hold a word but were too large to list the lines of.
    pub too_large: usize,
}

/// One matching line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    /// Where on the line the word found starts, in bytes from its start.
    pub column: usize,
    /// Which line of the file it is, counting from one.
    pub line: usize,
    /// The file holding it.
    pub path: PathBuf,
    /// The line itself, with trailing whitespace dropped.
    pub text: String,
}

// ========================================================================
// Functions
// ========================================================================

/// The index of the next label holding `query`, looking one past `from` and
/// wrapping once so the row under the cursor is tried last. Matching is
/// [`match_spans`]'s, which keeps an editor's search free of a pattern engine.
pub fn find_match(
    labels: &[impl AsRef<str>],
    query: &str,
    from: usize,
    forward: bool,
) -> Option<usize> {
    let total = labels.len();
    if query.is_empty() || total == 0 {
        return None;
    }
    (1..=total)
        .map(|step| {
            if forward {
                (from + step) % total
            } else {
                (from + total - step) % total
            }
        })
        .find(|&index| contains_match(labels[index].as_ref(), query))
}

/// What a search over rows comes to with the cursor on row `at`: the rows
/// holding `query` are the matches, since a row is what `n` steps to.
pub fn row_search_report(
    labels: &[impl AsRef<str>],
    query: &str,
    at: usize,
    reverse: bool,
) -> SearchReport {
    let mut report = SearchReport {
        query: query.to_string(),
        reverse,
        ..SearchReport::default()
    };
    for (row, label) in labels.iter().enumerate() {
        if contains_match(label.as_ref(), query) {
            report.total += 1;
            if row == at {
                report.index = report.total;
            }
        }
    }
    report
}

/// Whether `query` occurs anywhere in `text`, by [`match_spans`]'s rule.
pub fn contains_match(text: &str, query: &str) -> bool {
    !match_spans(text, query).is_empty()
}

// ========================================================================
// JumpPreview
// ========================================================================

impl JumpPreview {
    /// `target` shown, the picker not drawn yet.
    pub fn new(target: usize) -> Self {
        Self {
            covered: None,
            target,
        }
    }

    /// The same preview, the picker covering `rows` screen rows.
    pub fn covering(self, rows: usize) -> Self {
        Self {
            covered: Some(rows),
            ..self
        }
    }

    /// Where the target's row goes on screen: in the middle of the rows the
    /// picker leaves uncovered.
    pub fn place(self) -> Place {
        Place::CenterInUncovered(self.covered)
    }

    /// Whether screen row `row` of a pane `screen_rows` tall is in sight
    /// above the picker, so a target already there is shown without
    /// scrolling: the text stays still while typing narrows the rows.
    pub fn shows(self, row: usize, screen_rows: usize) -> bool {
        row < uncovered_rows(self.covered, screen_rows)
    }
}

// ========================================================================
// JumpTarget
// ========================================================================

impl JumpTarget {
    /// A place called `label`, drawn without an icon.
    pub fn new(target: usize, label: String) -> Self {
        Self {
            depth: 0,
            detail: None,
            icon: None,
            label,
            target,
        }
    }

    /// The same place, with `detail` drawn dim at its row's right.
    pub fn with_detail(self, detail: String) -> Self {
        Self {
            detail: Some(detail),
            ..self
        }
    }

    /// The same place, set in `depth` levels below the shallowest.
    pub fn with_depth(self, depth: usize) -> Self {
        Self { depth, ..self }
    }

    /// The same place, drawn with `icon` before its label.
    pub fn with_icon(self, icon: IconKind) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }
}

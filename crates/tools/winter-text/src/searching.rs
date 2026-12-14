//! The search the text editor shows, for the window's status bar and find
//! card: Cherry's, the pattern being typed or the one whose matches are
//! painted, with which match the cursor is on of how many. Cherry counts by
//! reading the whole file, so the count is kept until the text, the cursor,
//! or the search changes, never worked out again each frame the window asks.

use cherry::ShownSearch;
use winter_model::search::SearchReport;

use super::TextEditor;
use super::session;

// ========================================================================
// Data Structures
// ========================================================================

/// A search as last reported, and what it was counted for.
#[derive(Clone, Debug)]
pub(crate) struct Counted {
    /// The text, the cursor, and the search it was counted for.
    key: CountKey,
    /// What it came to.
    report: SearchReport,
}

/// What a count holds for: the text as it read, the cursor, and the search.
#[derive(Clone, Debug, Eq, PartialEq)]
struct CountKey {
    /// The cursor, as a character offset.
    cursor: usize,
    /// The search counted.
    search: ShownSearch,
    /// The document's version.
    version: u64,
}

// ========================================================================
// TextEditor: the search shown
// ========================================================================

impl TextEditor {
    /// The search the view shows and its count, counted again only when
    /// the text, the cursor, or the search changed since the last ask.
    pub(crate) fn searched(&self) -> Option<SearchReport> {
        session::with(|session| {
            let view = self.view_id();
            let search = session.editor.shown_search(view)?;
            let key = CountKey {
                cursor: session.editor.view(view)?.cursor(),
                version: session.editor.document_version(self.document)?,
                search,
            };
            let mut counted = self.counted.borrow_mut();
            if let Some(counted) = counted.as_ref().filter(|counted| counted.key == key) {
                return Some(counted.report.clone());
            }
            let count = session.editor.search_count(view).unwrap_or_default();
            let report = SearchReport {
                index: count.current,
                query: key.search.pattern.clone(),
                reverse: key.search.is_backward,
                total: count.total,
            };
            *counted = Some(Counted {
                key,
                report: report.clone(),
            });
            Some(report)
        })
    }
}

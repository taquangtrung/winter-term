//! `LaTeX: Find Citation` (`M-S-c` in a LaTeX file): every entry of the
//! project's `.bib` files in a list to search by key, title, author, or
//! year, the one picked inserted at the cursor as `\cite{key}`, or as the
//! key alone where the cursor is already inside a citation.

use cherry::Edit;
use winter_model::editor::{EditorOutcome, PickPlacement, PickRequest, PromptReply};

use super::sources::bib::{self, Entry};
use super::sources::project;
use super::{TextEditor, session};

// ========================================================================
// Constants
// ========================================================================

/// The tag the list is asked under, so its answer comes back here.
const ASK_CITATION: &str = "citation";

/// The extension of a bibliography.
const BIB: &str = "bib";

/// The scope the LaTeX grammar puts a citation's keys in.
const CITATION_SCOPE: &str = "meta.citation";

// ========================================================================
// TextEditor: citations
// ========================================================================

impl TextEditor {
    /// Lists the project's citations to pick one to insert.
    pub(super) fn find_citation(&mut self) -> EditorOutcome {
        let root = project::root_of(&self.path);
        let files = project::files_with(&root, BIB);
        let mut entries: Vec<Entry> = files
            .paths
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .flat_map(|text| bib::entries(&text))
            .collect();
        entries.dedup_by(|a, b| a.key == b.key);
        self.citations = entries
            .iter()
            .map(|entry| (label_of(entry), entry.key.clone()))
            .collect();
        let left_out = match files.cut {
            true => ", not every folder searched",
            false => "",
        };
        EditorOutcome::Pick(PickRequest {
            icons: Vec::new(),
            items: self
                .citations
                .iter()
                .map(|(label, _)| label.clone())
                .collect(),
            label: format!("{} citations{left_out}", self.citations.len()),
            placeholder: "Key, title, author, or year".to_owned(),
            placement: PickPlacement::default(),
            tag: ASK_CITATION,
        })
    }

    /// Inserts the citation picked from the list; `None` for an answer to
    /// another question.
    pub(super) fn on_citation_prompt(&mut self, reply: &PromptReply) -> Option<EditorOutcome> {
        if reply.tag != ASK_CITATION {
            return None;
        }
        let key = reply.answer.as_deref().and_then(|answer| {
            let found = self.citations.iter().find(|(label, _)| label == answer);
            found.map(|(_, key)| key.clone())
        });
        self.citations.clear();
        if let Some(key) = key {
            self.insert_citation(&key);
        }
        Some(EditorOutcome::Consumed)
    }

    /// Types `key` at the cursor: alone inside a citation, else in one.
    fn insert_citation(&mut self, key: &str) {
        let view = self.view_id();
        session::with(|session| {
            let Some(cursor) = session.editor.view(view).map(cherry::View::cursor) else {
                return;
            };
            let inside = session
                .editor
                .scopes_before(view, cursor)
                .is_some_and(|token| {
                    token
                        .scopes
                        .iter()
                        .any(|scope| scope.starts_with(CITATION_SCOPE))
                });
            let text = match inside {
                true => key.to_string(),
                false => format!("\\cite{{{key}}}"),
            };
            session
                .editor
                .apply_edits(view, vec![Edit::new(cursor..cursor, &text)]);
            session
                .editor
                .set_cursor(view, cursor + text.chars().count());
        });
    }
}

// ========================================================================
// Functions
// ========================================================================

/// How an entry reads in the list: its key, then its title, authors, and
/// year, so any of them finds it.
fn label_of(entry: &Entry) -> String {
    let about: Vec<&str> = [
        entry.title.as_deref(),
        entry.author.as_deref(),
        entry.year.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect();
    match about.is_empty() {
        true => entry.key.clone(),
        false => format!("{}  {}", entry.key, about.join(", ")),
    }
}

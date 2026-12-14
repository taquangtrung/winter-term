//! The words of a file's prose that are spelled wrong: the spelling
//! back-end, finding them again as the text changes and publishing them to
//! [`winter_lsp::diagnostics`], which lays them on the text with every other
//! checker's problems. Only the prose is checked: a LaTeX file's text but
//! not its commands, a Markdown file's but not its code. LaTeX, BibTeX, and
//! Markdown files are checked from the moment they open, always off the
//! window's thread: a short file's answer is waited on briefly, so it lands
//! with the key typed, and a long file is checked once typing pauses. Each
//! line's findings are kept, so a check reads again only the lines that
//! changed. While a word is being typed, its own finding is not drawn.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cherry::DocumentId;
use winter_base::project;
use winter_lsp::diagnostics::{self, Backend};
use winter_lsp::protocol::{self, Diagnostic, Range, Severity};
use winter_model::background::Background;
use winter_spell::{LineCache, Prose, prose_for_extension, shared};

use super::session::Session;

// ========================================================================
// Constants
// ========================================================================

/// What a card names as having found a word spelled wrong.
pub(super) const SOURCE: &str = "spelling";

/// How bad a word spelled wrong is: a remark, so a server's own warning or
/// error over it still shows.
const SEVERITY: Severity = Severity::Information;

/// Past this many bytes, a file is checked again only once typing pauses,
/// and off the window's thread.
const LONG_PAST_BYTES: usize = 64 * 1024;

/// How long typing pauses before a long file is checked again.
const SETTLE: Duration = Duration::from_millis(400);

/// The thread a file is checked on.
const CHECK_THREAD: &str = "winter spelling";

/// How long a short file's check is waited on, so its answer lands with
/// the key typed; one that takes longer lands on a later frame.
const SHORT_WAIT: Duration = Duration::from_millis(4);

// ========================================================================
// Data Structures
// ========================================================================

/// What one check found: the document's version and the dictionary's
/// generation it checked, the words spelled wrong, and each line's
/// findings for the next check.
type Checked = ((u64, u64), Vec<Diagnostic>, LineCache);

/// Where checking one document stands.
#[derive(Debug)]
pub(crate) struct Spelling {
    /// The document's version and the dictionary's generation it was last
    /// checked at.
    checked: Option<(u64, u64)>,
    /// When it was last checked, for a long one to wait for typing to
    /// pause.
    checked_at: Option<Instant>,
    /// Each line's findings at the last check; out with the check running.
    lines: Option<LineCache>,
    /// The root of the project the file is in, whose own words count as
    /// spelled right in it.
    project: Option<PathBuf>,
    /// What kind of prose the file is.
    prose: Prose,
    /// The check on its thread, with the version and generation it checks.
    running: Option<Background<Checked>>,
}

// ========================================================================
// Session: spelling
// ========================================================================

impl Session {
    /// Starts checking `document`, the file at `path`, where it is LaTeX,
    /// BibTeX, or Markdown.
    pub(crate) fn spell_from_the_start(&mut self, document: DocumentId, path: &Path) {
        let Some(prose) = prose_of(path) else {
            return;
        };
        if !matches!(prose, Prose::Latex | Prose::Bibtex | Prose::Markdown) {
            return;
        }
        let spelling = Spelling {
            checked: None,
            checked_at: None,
            lines: Some(LineCache::new()),
            project: path.parent().and_then(project::marked_root),
            prose,
            running: None,
        };
        self.spelling.insert(document, spelling);
    }

    /// Checks `document` again where it changed or a word was taken as
    /// spelled right since, on a thread of its own, publishing what was
    /// found: a short one's answer waited on briefly, a long one checked
    /// once typing pauses and taken once it is done.
    pub(crate) fn check_spelling(&mut self, document: DocumentId) {
        let version = self.editor.document_version(document).unwrap_or(0);
        let Some(path) = self.files.get(&document).map(|file| file.path.clone()) else {
            return;
        };
        let Some(spelling) = self.spelling.get_mut(&document) else {
            return;
        };
        if let Some(running) = spelling.running.take_if(|running| running.is_done())
            && let Some(done) = running.poll()
        {
            take(spelling, &path, done);
        }
        let now = (version, shared::generation());
        if spelling.checked == Some(now) || spelling.running.is_some() {
            return;
        }
        // A large file is not checked: the copy alone takes most of a
        // second on each change.
        if self.is_large(document) {
            return;
        }
        // Copied only when there is something to check: this runs each
        // frame, and the copy is the whole document.
        let lines = self.lines(document);
        let Some(spelling) = self.spelling.get_mut(&document) else {
            return;
        };
        let long = lines.iter().map(|line| line.len() + 1).sum::<usize>() > LONG_PAST_BYTES;
        let settled = spelling.checked_at.is_none_or(|at| at.elapsed() >= SETTLE);
        if long && !settled {
            return;
        }
        spelling.checked_at = Some(Instant::now());
        let (prose, project) = (spelling.prose, spelling.project.clone());
        let mut cache = spelling.lines.take().unwrap_or_default();
        let running = Background::start(CHECK_THREAD, move |_| {
            let found = find(&lines, prose, project.as_deref(), now.1, &mut cache);
            (now, found, cache)
        });
        match long {
            true => spelling.running = Some(running),
            false => match running.wait(SHORT_WAIT) {
                Some(done) => take(spelling, &path, done),
                None => spelling.running = Some(running),
            },
        }
    }

    /// When `document`'s spelling next wants a look: a long one's check
    /// once typing has paused, or its thread done.
    pub(crate) fn spelling_due(&self, document: DocumentId) -> Option<Instant> {
        let spelling = self.spelling.get(&document)?;
        if spelling.running.is_some() {
            return Some(Instant::now() + SETTLE / 4);
        }
        let changed =
            spelling.checked.map(|(version, _)| version) != self.editor.document_version(document);
        changed.then(|| {
            spelling
                .checked_at
                .map_or_else(Instant::now, |at| at + SETTLE)
        })
    }

    /// Stops checking `document`, its findings taken back.
    pub(crate) fn stop_spelling(&mut self, document: DocumentId) {
        if self.spelling.remove(&document).is_none() {
            return;
        }
        if let Some(file) = self.files.get(&document) {
            diagnostics::publish(Backend::Spelling, &file.path, Vec::new());
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Takes what a check of the file at `path` found: published, and its
/// lines kept for the next.
fn take(spelling: &mut Spelling, path: &Path, (checked, found, lines): Checked) {
    spelling.checked = Some(checked);
    spelling.lines = Some(lines);
    diagnostics::publish(Backend::Spelling, path, found);
}

/// The kind of prose the file at `path` is, by its extension.
fn prose_of(path: &Path) -> Option<Prose> {
    prose_for_extension(path.extension()?.to_str()?)
}

/// The words of `lines`' prose the dictionary does not know, and the
/// project at `project` does not take as spelled right, as the problems
/// the store keeps. The lines `cache` holds from the last check under the
/// dictionary's `generation` are not looked at again.
fn find(
    lines: &[String],
    prose: Prose,
    project: Option<&Path>,
    generation: u64,
    cache: &mut LineCache,
) -> Vec<Diagnostic> {
    let text = lines.join("\n");
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in lines {
        starts.push(at);
        at += line.len() + 1;
    }
    shared::dictionary()
        .misspellings_in_cached(&text, prose, generation, cache)
        .into_iter()
        .filter(|token| {
            !text
                .get(token.start..token.end)
                .is_some_and(|word| shared::accepts(word, project))
        })
        .filter_map(|token| {
            let row = starts
                .partition_point(|start| *start <= token.start)
                .saturating_sub(1);
            let (line, start) = (lines.get(row)?, starts.get(row)?);
            let column = |byte: usize| line[..(byte - start).min(line.len())].chars().count();
            let (from, to) = (column(token.start), column(token.end));
            let word: String = line.chars().skip(from).take(to - from).collect();
            Some(Diagnostic {
                code: None,
                message: format!("\"{word}\" is not in the dictionary"),
                range: Range {
                    end: protocol::position_in(lines, row, to),
                    start: protocol::position_in(lines, row, from),
                },
                severity: SEVERITY,
                source: Some(SOURCE.to_owned()),
            })
        })
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_markdown_file_s_misspelling_is_found_on_its_line_and_its_code_is_not() {
        let lines: Vec<String> = ["Hello wrold", "", "`wrold` in code"]
            .map(String::from)
            .to_vec();
        let found = find(&lines, Prose::Markdown, None, 0, &mut LineCache::new());
        assert_eq!(found.len(), 1, "{found:?}");
        let range = found[0].range;
        assert_eq!(
            (range.start.line, range.start.character, range.end.character),
            (0, 6, 11)
        );
        assert_eq!(found[0].message, "\"wrold\" is not in the dictionary");
    }
}

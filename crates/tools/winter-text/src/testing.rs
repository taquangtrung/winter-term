//! What running tests shows in the text: a mark left of each test's line
//! saying how it stands, dimmed once the file has changed since it ran.
//! The window says what is known of each file's tests.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use cherry::misty::HighlightStyle;
use cherry::{DecorationKind, DocumentId, HighlightId, Sign};
use misty::{Theme, ThemeToken};
use winter_test::{FileResults, Language, State, TestResult};

use super::session::{self, Session};

// ========================================================================
// Constants
// ========================================================================

/// The owner of the tests' signs.
const TESTS: &str = "tests";

/// Where the theme's palette has the green of a test that passed: the one
/// lines added are marked in.
const GREEN: usize = 2;

/// What the tooltip of a mark dimmed says of it.
const CHANGED_SINCE: &str = "The file has changed since";

// ========================================================================
// Data Structures
// ========================================================================

/// What is known of the tests across the files, open or not.
#[derive(Debug, Default)]
pub(super) struct Testing {
    /// When each document last changed, as far as it was looked at.
    edits: HashMap<DocumentId, Edited>,
    files: HashMap<PathBuf, FileResults>,
    laid: HashMap<DocumentId, Laid>,
    /// Counts the changes to `files`.
    revision: u64,
}

/// When a document last changed.
#[derive(Clone, Copy, Debug)]
struct Edited {
    at: SystemTime,
    /// The version it was at when looked at.
    version: Option<u64>,
}

/// What is laid in a document, so it is laid again only when it changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Laid {
    /// The number of the first of the styles it is drawn in.
    base: usize,
    /// Whether every mark is dimmed: the signs follow edits by themselves,
    /// so another edit changes nothing.
    is_old: bool,
    revision: u64,
    /// The document's version it was laid at.
    version: Option<u64>,
}

/// The styles the marks are drawn in, by their place after the first.
#[derive(Clone, Copy)]
enum Look {
    Failed,
    Passed,
    Quiet,
    Running,
}

// ========================================================================
// Session: the marks
// ========================================================================

impl Session {
    /// Lay the marks of `document`'s tests in it, where they changed, their
    /// highlight ids numbered from `base`: the styles to draw them by.
    pub(crate) fn lay_testing(
        &mut self,
        document: DocumentId,
        base: usize,
        theme: &Theme,
    ) -> Vec<HighlightStyle> {
        let path = self.files.get(&document).map(|file| file.path.clone());
        let language = path.as_deref().and_then(Language::of);
        let known = path.and_then(|path| self.testing.files.get(&path));
        let (Some(language), Some(known)) = (language, known) else {
            if self.testing.laid.remove(&document).is_some() {
                self.editor.clear_decorations(document, TESTS);
            }
            return Vec::new();
        };
        let known = known.clone();
        let edited = self.note_edit(document);
        let now = Laid {
            base,
            is_old: false,
            revision: self.testing.revision,
            version: edited.version,
        };
        let is_laid = self.testing.laid.get(&document).is_some_and(|laid| {
            let same_text = laid.is_old || laid.version == now.version;
            laid.base == base && laid.revision == now.revision && same_text
        });
        if !is_laid {
            let is_old = self.lay_test_marks(document, base, language, &known, edited.at);
            self.testing.laid.insert(document, Laid { is_old, ..now });
        }
        styles(theme)
    }

    /// Lay a mark by each test of `document` that `known` tells of, dimmed
    /// where its run started before `edited`. Whether all are dimmed.
    fn lay_test_marks(
        &mut self,
        document: DocumentId,
        base: usize,
        language: Language,
        known: &FileResults,
        edited: SystemTime,
    ) -> bool {
        let text = self.lines(document).join("\n");
        let mut is_old = true;
        let marks = language.tests_in(&text).into_iter().filter_map(|found| {
            let result = known.of(&found.name)?;
            let old = result.started < edited;
            is_old &= old;
            let (text, look) = look_of(result.state);
            let look = if old { Look::Quiet } else { look };
            let id = u16::try_from(base + look as usize).unwrap_or(u16::MAX);
            let kind = DecorationKind::Background(HighlightId::new(id));
            let line = (found.line as usize).saturating_sub(1);
            Some(Sign::new(line, text, kind).with_note(note_of(result, old)))
        });
        let marks = marks.collect();
        self.editor.set_signs(document, TESTS, marks);
        is_old
    }

    /// Look at whether `document` has changed, and when it last did.
    fn note_edit(&mut self, document: DocumentId) -> Edited {
        let version = self.editor.document_version(document);
        let edited = match self.testing.edits.get(&document) {
            Some(edited) if edited.version == version => *edited,
            Some(_) => Edited {
                at: SystemTime::now(),
                version,
            },
            // One just opened is as old as its file.
            None => {
                let path = self.files.get(&document).map(|file| &file.path);
                let written = path.and_then(|path| fs::metadata(path).ok()?.modified().ok());
                Edited {
                    at: written.unwrap_or(SystemTime::UNIX_EPOCH),
                    version,
                }
            }
        };
        self.testing.edits.insert(document, edited);
        edited
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Shows `files`, what is known of the tests of each file, beside them, in
/// place of what was shown before.
pub fn mark_tests(files: HashMap<PathBuf, FileResults>) {
    session::with(|session| {
        session.testing.files = files;
        session.testing.revision += 1;
    });
}

/// The moment a run of tests starts: what was edited before it is what it
/// runs, once saved, and what is edited after it is not.
pub fn start_of_tests() -> SystemTime {
    session::with(|session| {
        let documents: Vec<DocumentId> = session.files.keys().copied().collect();
        session
            .testing
            .edits
            .retain(|document, _| documents.contains(document));
        for document in documents {
            session.note_edit(document);
        }
    });
    SystemTime::now()
}

/// The sign of a test in `state`.
fn look_of(state: State) -> (&'static str, Look) {
    match state {
        State::Failed => ("\u{2717}", Look::Failed),
        State::Ignored => ("\u{25cb}", Look::Quiet),
        State::NotRun => ("?", Look::Quiet),
        State::Passed => ("\u{2713}", Look::Passed),
        State::Running => ("\u{25cc}", Look::Running),
    }
}

/// What the mark of `result` says, `old` where the file has changed.
fn note_of(result: &TestResult, old: bool) -> String {
    let state = match result.state {
        State::Failed => "Test failed",
        State::Ignored => "Test ignored",
        State::NotRun => "Test not run",
        State::Passed => "Test passed",
        State::Running => "Test running",
    };
    let mut note = vec![state.to_string()];
    note.extend(result.message.iter().cloned());
    if old {
        note.push(CHANGED_SINCE.to_string());
    }
    note.join("\n")
}

/// The styles of the marks, in the order of [`Look`].
fn styles(theme: &Theme) -> Vec<HighlightStyle> {
    let green = theme.palette.colors.get(GREEN).copied();
    let passed = green.unwrap_or(theme.accent);
    [
        theme.danger,
        passed,
        theme.muted,
        theme.color(ThemeToken::Busy),
    ]
    .map(|color| HighlightStyle {
        foreground: Some(color),
        ..HighlightStyle::default()
    })
    .to_vec()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::editor::Page;
    use winter_model::input::{Key, KeyCode};
    use winter_test::{Covers, Project, Reader, Results};

    use super::*;
    use crate::TextEditor;

    /// What a run started at `started` that failed `test_a` leaves of the
    /// Python file `path`.
    fn failed(path: &std::path::Path, started: SystemTime) -> FileResults {
        let project = Project::Python(path.parent().expect("a folder").to_path_buf());
        let mut results = Results::default();
        results.begin(&Covers::All(Language::Python), started);
        let mut reader = Reader::new(&project);
        reader.read("t.py::test_a FAILED [ 50%]", &mut results);
        reader.read("t.py::test_b PASSED [100%]", &mut results);
        let located = project.locate(path).expect("found");
        results.in_file(&located.suite, "")
    }

    #[test]
    fn test_marks_stand_by_their_tests_and_dim_once_the_text_changes() {
        let dir = std::env::temp_dir().join(format!("winter-testing-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("t.py");
        let text =
            "def test_a():\n    pass\n\ndef test_b():\n    pass\n\ndef test_c():\n    pass\n";
        fs::write(&path, text).expect("written");
        let mut editor = TextEditor::new(path.clone(), None).expect("opens");
        let document = editor.document;
        let theme = Theme::default();
        let lay = || {
            session::with(|session| {
                session.lay_testing(document, 0, &theme);
                let signs = session.editor.signs(document, TESTS);
                let look = |sign: &Sign| match sign.kind {
                    DecorationKind::Background(id) => id == HighlightId::new(Look::Quiet as u16),
                    _ => false,
                };
                signs
                    .iter()
                    .map(|sign| (sign.line, sign.text.clone(), look(sign)))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(lay(), [], "nothing is known");
        let run = || {
            mark_tests(HashMap::from([(
                path.clone(),
                failed(&path, start_of_tests()),
            )]))
        };
        run();
        let mark = |line, text: &str, dim| (line, text.to_string(), dim);
        assert_eq!(
            lay(),
            [mark(0, "\u{2717}", false), mark(3, "\u{2713}", false)]
        );
        for key in "Onew".chars() {
            editor.on_key(&Key::plain(KeyCode::Char(key)));
        }
        let moved = [mark(1, "\u{2717}", true), mark(4, "\u{2713}", true)];
        assert_eq!(lay(), moved, "dimmed, and moved along");
        run();
        assert_eq!(
            lay()[0],
            mark(1, "\u{2717}", false),
            "run again as it is now"
        );
        mark_tests(HashMap::new());
        assert_eq!(lay(), [], "forgotten");
        let _ = fs::remove_dir_all(dir);
    }
}

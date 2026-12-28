//! What pytest prints when asked for a line a test: each test's file and
//! name with how it ended, then what the failed ones raised.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::project::python_suite;
use crate::results::{Place, Results, State, Suite};

// ========================================================================
// Constants
// ========================================================================

/// The word a test's line ends with, and what it means. One expected to
/// fail that does is as well as one that passes.
const WORDS: [(&str, State); 6] = [
    ("PASSED", State::Passed),
    ("FAILED", State::Failed),
    ("ERROR", State::Failed),
    ("SKIPPED", State::Ignored),
    ("XFAIL", State::Passed),
    ("XPASS", State::Passed),
];

/// What heads the errors of a test's surroundings, before its name.
const AROUND: [&str; 2] = ["ERROR at setup of ", "ERROR at teardown of "];

/// What heads the error of a file that could not be read for tests.
const COLLECTING: &str = "ERROR collecting ";

/// The heading of the list of failures at the end, which repeats them.
const SUMMARY: &str = "short test summary info";

// ========================================================================
// Data Structures
// ========================================================================

/// Reads pytest's output.
#[derive(Debug)]
pub(super) struct PytestReader {
    /// Where it runs.
    dir: PathBuf,
    /// The failed tests whose errors have not been read, in order.
    failed: Vec<Test>,
    /// Whether it said how it all ended.
    is_done: bool,
    /// What the lines read now are.
    part: Part,
    /// The suites met.
    suites: Vec<Arc<Suite>>,
    /// The test named on a line its result is not on.
    unsettled: Option<Test>,
}

/// A part of the output.
#[derive(Debug)]
enum Part {
    /// The errors raised.
    Errors(Option<Test>),
    /// A line for each test.
    Progress,
    /// The list that repeats the failures.
    Summary,
}

/// A test and its suite.
#[derive(Clone, Debug)]
struct Test {
    name: String,
    suite: Arc<Suite>,
}

// ========================================================================
// PytestReader
// ========================================================================

impl PytestReader {
    /// A reader of a run in `dir`.
    pub(super) fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            failed: Vec::new(),
            is_done: false,
            part: Part::Progress,
            suites: Vec::new(),
            unsettled: None,
        }
    }

    /// Whether it got as far as looking for tests.
    pub(super) fn has_started(&self) -> bool {
        self.is_done || !self.suites.is_empty()
    }

    /// Take the output's line `at`.
    pub(super) fn read(&mut self, line: &str, at: usize, results: &mut Results) {
        if let Some(title) = heading(line, '=') {
            self.part = match title {
                "FAILURES" | "ERRORS" => Part::Errors(None),
                SUMMARY => Part::Summary,
                title => {
                    // The last line counts the tests and says how long.
                    self.is_done |= title.contains(" in ") && title.contains('s');
                    return;
                }
            };
            return;
        }
        match &self.part {
            Part::Errors(_) => self.read_error(line, at, results),
            Part::Progress => self.read_progress(line, at, results),
            Part::Summary => {}
        }
    }

    /// The command ended: settle the test it died in, if it did.
    pub(super) fn end(&mut self, results: &mut Results) {
        if self.is_done {
            for suite in &self.suites {
                results.end_suite(suite);
            }
        } else if let Some(test) = self.unsettled.take() {
            results.fail_suite(&test.suite, format!("Python died in {}", test.name));
        } else if let Some(suite) = self.suites.last() {
            results.fail_suite(suite, "pytest stopped before its end");
        }
    }

    /// Take a line that may say what became of a test.
    fn read_progress(&mut self, line: &str, at: usize, results: &mut Results) {
        let said = without_progress(line);
        let settled = settled(said);
        let (test, state, reason) = match (settled, self.unsettled.take()) {
            (Some((id, state, reason)), unsettled) => {
                // What the test wrote can come between it and its result.
                match self.test(id).or(unsettled) {
                    Some(test) => (test, state, reason),
                    None => return,
                }
            }
            (None, unsettled) => {
                self.unsettled = self.test(first_id(said)).or(unsettled);
                return;
            }
        };
        results.report(&test.suite, &test.name, state, at);
        if let Some(result) = results.result_mut(&test.suite, &test.name) {
            result.say(reason);
        }
        if state == State::Failed {
            self.failed.push(test);
        }
    }

    /// The test pytest calls `id`: `path/file.py::Class::name[case]`.
    fn test(&mut self, id: &str) -> Option<Test> {
        let (file, name) = id.trim().split_once("::")?;
        if !file.ends_with(".py") {
            return None;
        }
        Some(Test {
            name: name.to_string(),
            suite: self.suite(file),
        })
    }

    /// The suite of `file`, as pytest names it.
    fn suite(&mut self, file: &str) -> Arc<Suite> {
        let suite = python_suite(&self.dir, &self.dir.join(file));
        if let Some(known) = self.suites.iter().find(|known| ***known == suite) {
            return known.clone();
        }
        let suite = Arc::new(suite);
        self.suites.push(suite.clone());
        suite
    }

    /// Take a line of the errors raised.
    fn read_error(&mut self, line: &str, at: usize, results: &mut Results) {
        if let Some(title) = heading(line, '_') {
            if let Some(file) = title.strip_prefix(COLLECTING) {
                let suite = self.suite(file);
                results.fail_suite(&suite, "its tests could not be read");
                self.part = Part::Errors(None);
                return;
            }
            let name = AROUND
                .iter()
                .find_map(|around| title.strip_prefix(around))
                .unwrap_or(title);
            // Only the name is given, its classes joined with dots.
            let test = self
                .failed
                .iter()
                .position(|test| test.name.replace("::", ".") == name)
                .map(|test| self.failed.remove(test));
            if let Some(test) = &test
                && let Some(result) = results.result_mut(&test.suite, &test.name)
            {
                result.output_line = Some(at);
            }
            self.part = Part::Errors(test);
            return;
        }
        let Part::Errors(Some(test)) = &self.part else {
            return;
        };
        let Some(result) = results.result_mut(&test.suite, &test.name) else {
            return;
        };
        if let Some(raised) = line.strip_prefix("E ") {
            result.say(raised.trim_start());
        } else if let Some((file, line)) = place_in(line) {
            let path = self.dir.join(file);
            // Where the test itself was says more than where a helper was.
            let own = test.suite.source.as_deref() == Some(path.as_path());
            if own || result.place.is_none() {
                result.place = Some(Place { line, path });
            }
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The title in a line filled out with `fill` on both sides.
fn heading(line: &str, fill: char) -> Option<&str> {
    let line = line.trim_end();
    let title = line.trim_matches(fill);
    let filled = line.len() - title.len();
    let title = title.strip_prefix(' ')?.strip_suffix(' ')?;
    (filled >= 2 && line.starts_with(fill) && line.ends_with(fill)).then_some(title)
}

/// `line` without how far the run has got, which it ends with, or starts
/// with where tests run on several processes.
fn without_progress(line: &str) -> &str {
    let is_progress = |text: &str| {
        text.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '%' | '/' | '.' | 's' | 'm'))
    };
    let line = line.trim_end();
    let line = match line
        .strip_prefix("[gw")
        .and_then(|rest| rest.split_once("] "))
    {
        Some((_, rest)) => match rest
            .strip_prefix('[')
            .and_then(|rest| rest.split_once("] "))
        {
            Some((progress, rest)) if is_progress(progress) => rest,
            _ => rest,
        },
        None => line,
    };
    match line
        .strip_suffix(']')
        .and_then(|rest| rest.rsplit_once(" ["))
    {
        Some((rest, progress)) if is_progress(progress) => rest.trim_end(),
        _ => line,
    }
}

/// The test, its result, and why, as `said` settles them.
fn settled(said: &str) -> Option<(&str, State, &str)> {
    WORDS.iter().find_map(|(word, state)| {
        if let Some(id) = said
            .strip_prefix(word)
            .and_then(|rest| rest.strip_prefix(' '))
            && id.contains("::")
        {
            return Some((id, *state, ""));
        }
        let (id, rest) = match said == *word {
            true => ("", ""),
            false => {
                let at = said.rfind(&format!(" {word}"))?;
                (&said[..at], &said[at + 1 + word.len()..])
            }
        };
        let reason = rest.trim();
        let is_reason = reason.starts_with('(') && reason.ends_with(')');
        (reason.is_empty() || is_reason).then(|| (id, *state, reason.trim_matches(['(', ')'])))
    })
}

/// The test `said` starts with, before what it wrote.
fn first_id(said: &str) -> &str {
    let end = match said.find('[') {
        Some(open) if !said[..open].contains(' ') => said[open..].find(']').map(|at| open + at + 1),
        _ => said.find(' '),
    };
    &said[..end.unwrap_or(said.len())]
}

/// The file and line in `path/file.py:12: Error`.
fn place_in(line: &str) -> Option<(&Path, u32)> {
    let (file, rest) = line.split_once(".py:")?;
    let number = rest.split(':').next()?.trim().parse().ok()?;
    let file = &line[..file.len() + ".py".len()];
    (!file.starts_with([' ', '>'])).then_some((Path::new(file), number))
}

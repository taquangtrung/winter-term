//! What is known of each test, from the runs so far.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::find::Language;

// ========================================================================
// Constants
// ========================================================================

/// How many lines of what a test wrote are kept for its message.
const MAX_MESSAGE_LINES: usize = 12;

/// What may follow a test's name in the name of one of its cases: a module
/// of them in Rust, a parameter in Python, a subtest in Go.
const CASE_MARKS: [&str; 3] = ["::", "[", "/"];

// ========================================================================
// Data Structures
// ========================================================================

/// What is known of a project's tests.
#[derive(Clone, Debug, Default)]
pub struct Results {
    /// How the last run ended; `None` while one goes on, or before any.
    pub outcome: Option<Outcome>,
    /// When the last run started.
    pub started: Option<SystemTime>,
    suites: BTreeMap<Arc<Suite>, SuiteResults>,
}

/// What is known of one suite's tests.
#[derive(Clone, Debug, Default)]
pub struct SuiteResults {
    /// Whether the run going on has got to it.
    begun: bool,
    /// Whether it ran to its end.
    ended: bool,
    /// Why it failed as a whole.
    pub fault: Option<String>,
    /// Where the run's output starts on it.
    pub output_line: Option<usize>,
    /// Its tests, by name.
    pub tests: BTreeMap<String, TestResult>,
}

/// What is known of one test.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TestResult {
    /// Why it failed or was skipped, as the run said it.
    pub message: Vec<String>,
    /// Where the run's output has what it wrote, counted from 0.
    pub output_line: Option<usize>,
    /// Where it failed.
    pub place: Option<Place>,
    /// What a run last said of it.
    pub reported: Option<State>,
    /// When the run its state is from started.
    pub started: SystemTime,
    /// How it stands.
    pub state: State,
}

/// How a test stands, the one to look at first leading.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum State {
    /// It failed.
    Failed,
    /// A run it is part of goes on.
    Running,
    /// A run was to run it and never said what became of it.
    NotRun,
    /// It was left out, as it says itself.
    Ignored,
    /// It passed.
    Passed,
}

/// A line of a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    /// The line, from 1.
    pub line: u32,
    /// The file.
    pub path: PathBuf,
}

/// Tests run by one program: a Cargo target, a Go package, a Python file.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Suite {
    /// What its files are in.
    pub dir: PathBuf,
    /// What it is written in.
    pub language: Language,
    /// The Cargo or Go package, or the Python file, as a command names it.
    pub package: String,
    /// What tells it from the other suites of its package, as Cargo's
    /// arguments.
    pub selector: Vec<String>,
    /// Its first file, where one is known.
    pub source: Option<PathBuf>,
}

/// One test: its suite and its full name there.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TestId {
    /// The suite.
    pub suite: Arc<Suite>,
    /// Its name.
    pub name: String,
}

/// Tests of one suite to be run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    /// Whether the names are whole ones, not parts of them.
    pub exact: bool,
    /// Their names; none for all of the suite.
    pub names: Vec<String>,
    /// The suite.
    pub suite: Arc<Suite>,
}

/// What a run takes in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Covers {
    /// Every test of a language.
    All(Language),
    /// These.
    These(Vec<Selection>),
}

/// How a run ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// No test started: the tests did not build, or the command is wrong.
    NotStarted,
    /// It was stopped.
    Stopped,
    /// It ran to its end.
    Whole,
}

/// How many tests stand how.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    /// Failed, a suite that failed as a whole counted as one.
    pub failed: usize,
    /// Left out.
    pub ignored: usize,
    /// Never reported.
    pub not_run: usize,
    /// Passed.
    pub passed: usize,
    /// Still to be reported.
    pub running: usize,
}

/// What is known of the tests of one file, by their names in it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FileResults {
    /// The tests.
    tests: BTreeMap<String, TestResult>,
}

// ========================================================================
// Counts
// ========================================================================

impl Counts {
    /// Count one more in `state`.
    fn add(&mut self, state: State) {
        match state {
            State::Failed => self.failed += 1,
            State::Ignored => self.ignored += 1,
            State::NotRun => self.not_run += 1,
            State::Passed => self.passed += 1,
            State::Running => self.running += 1,
        }
    }

    /// All of them.
    pub fn total(self) -> usize {
        self.failed + self.ignored + self.not_run + self.passed + self.running
    }

    /// The counts that are not zero, in words.
    pub fn in_words(self) -> String {
        let counts = [
            (self.failed, "failed"),
            (self.running, "running"),
            (self.not_run, "not run"),
            (self.passed, "passed"),
            (self.ignored, "ignored"),
        ];
        let said: Vec<String> = counts
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, state)| format!("{count} {state}"))
            .collect();
        said.join(", ")
    }
}

// ========================================================================
// Covers
// ========================================================================

impl Covers {
    /// Whether the test `name` of `suite` is one of them.
    fn takes(&self, suite: &Suite, name: &str) -> bool {
        match self {
            Self::All(language) => suite.language == *language,
            Self::These(selections) => selections
                .iter()
                .any(|selection| *selection.suite == *suite && selection.takes(name)),
        }
    }

    /// Whether all of `suite` is.
    fn takes_whole(&self, suite: &Suite) -> bool {
        match self {
            Self::All(language) => suite.language == *language,
            Self::These(selections) => selections
                .iter()
                .any(|selection| *selection.suite == *suite && selection.names.is_empty()),
        }
    }
}

// ========================================================================
// FileResults
// ========================================================================

impl FileResults {
    /// Whether nothing is known.
    pub fn is_empty(&self) -> bool {
        self.tests.is_empty()
    }

    /// What is known of the test `name`: its own result, else that of the
    /// case of it to look at first.
    pub fn of(&self, name: &str) -> Option<&TestResult> {
        self.tests.get(name).or_else(|| {
            self.tests
                .range(name.to_string()..)
                .take_while(|(case, _)| case.starts_with(name))
                .filter(|(case, _)| is_case_of(case, name))
                .map(|(_, result)| result)
                .min_by_key(|result| result.state)
        })
    }
}

// ========================================================================
// Results
// ========================================================================

impl Results {
    // --------------------------------------------------------------------
    // Asking
    // --------------------------------------------------------------------

    /// Each suite and what is known of it.
    pub fn suites(&self) -> impl Iterator<Item = (&Arc<Suite>, &SuiteResults)> {
        self.suites.iter()
    }

    /// What is known of the test `id`.
    pub fn test(&self, id: &TestId) -> Option<&TestResult> {
        self.suites.get(&id.suite)?.tests.get(&id.name)
    }

    /// How many tests stand how.
    pub fn counts(&self) -> Counts {
        self.counted(|_| true)
    }

    /// How many of the last run's tests stand how.
    pub fn last_counts(&self) -> Counts {
        self.counted(|result| Some(result.started) == self.started)
    }

    /// The counts of the tests `takes` accepts, and of the suites that
    /// failed as a whole.
    fn counted(&self, takes: impl Fn(&TestResult) -> bool) -> Counts {
        let mut counts = Counts::default();
        for suite in self.suites.values() {
            counts.failed += usize::from(suite.fault.is_some());
            for result in suite.tests.values().filter(|result| takes(result)) {
                counts.add(result.state);
            }
        }
        counts
    }

    /// What failed when it was last run, to be run again: a suite that
    /// failed as a whole is taken whole. A test a later run never got to
    /// is still one that failed.
    pub fn failed(&self) -> Vec<Selection> {
        let failed = |(suite, results): (&Arc<Suite>, &SuiteResults)| {
            let names: Vec<String> = match results.fault {
                Some(_) => Vec::new(),
                None => results
                    .tests
                    .iter()
                    .filter(|(_, result)| result.reported == Some(State::Failed))
                    .map(|(name, _)| name.clone())
                    .collect(),
            };
            (results.fault.is_some() || !names.is_empty()).then(|| Selection {
                exact: true,
                names,
                suite: suite.clone(),
            })
        };
        self.suites.iter().filter_map(failed).collect()
    }

    /// The results of `suite` whose names start with `prefix`, by what
    /// follows it: those of one file.
    pub fn in_file(&self, suite: &Suite, prefix: &str) -> FileResults {
        let Some(results) = self.suites.get(suite) else {
            return FileResults::default();
        };
        let tests = results
            .tests
            .range(prefix.to_string()..)
            .take_while(|(name, _)| name.starts_with(prefix))
            .map(|(name, result)| (name[prefix.len()..].to_string(), result.clone()))
            .collect();
        FileResults { tests }
    }

    // --------------------------------------------------------------------
    // A run
    // --------------------------------------------------------------------

    /// A run of `covers` starts at `now`: what it takes in is running.
    pub fn begin(&mut self, covers: &Covers, now: SystemTime) {
        self.outcome = None;
        self.started = Some(now);
        if let Covers::These(selections) = covers {
            for selection in selections {
                let suite = self.suites.entry(selection.suite.clone()).or_default();
                for name in selection.names.iter().filter(|_| selection.exact) {
                    let known = suite.tests.entry(name.clone());
                    known.or_insert_with(|| TestResult::new(State::Running, now));
                }
            }
        }
        for (suite, results) in &mut self.suites {
            results.begun = false;
            results.ended = false;
            if covers.takes_whole(suite) {
                results.fault = None;
            }
            for (name, result) in &mut results.tests {
                if covers.takes(suite, name) {
                    result.started = now;
                    result.state = State::Running;
                }
            }
        }
    }

    /// The run has got to `suite`, at the output's line `line`.
    pub(crate) fn begin_suite(&mut self, suite: &Arc<Suite>, line: usize) {
        let results = self.suites.entry(suite.clone()).or_default();
        results.begun = true;
        results.output_line = Some(line);
        results.fault = None;
    }

    /// The run is done with `suite`, which reported all it ran.
    pub(crate) fn end_suite(&mut self, suite: &Arc<Suite>) {
        if let Some(results) = self.suites.get_mut(suite) {
            results.ended = true;
        }
    }

    /// `suite` failed as a whole, as `why` says.
    pub(crate) fn fail_suite(&mut self, suite: &Arc<Suite>, why: impl Into<String>) {
        let results = self.suites.entry(suite.clone()).or_default();
        results.begun = true;
        results.ended = false;
        results.fault = Some(why.into());
    }

    /// The run said that `name` of `suite` is `state`, at the output's line
    /// `line`.
    pub(crate) fn report(&mut self, suite: &Arc<Suite>, name: &str, state: State, line: usize) {
        let now = self.started.unwrap_or(SystemTime::UNIX_EPOCH);
        let results = self.suites.entry(suite.clone()).or_default();
        results.begun = true;
        results.tests.insert(
            name.to_string(),
            TestResult {
                output_line: Some(line),
                reported: Some(state),
                ..TestResult::new(state, now)
            },
        );
    }

    /// The result of `name` of `suite`, to add to.
    pub(crate) fn result_mut(&mut self, suite: &Suite, name: &str) -> Option<&mut TestResult> {
        self.suites.get_mut(suite)?.tests.get_mut(name)
    }

    /// The run ended as `outcome` says. A test it was to run and never
    /// reported is gone where its suite ran to its end, and not run where
    /// it did not.
    pub(crate) fn end(&mut self, outcome: Outcome) {
        self.outcome = Some(outcome);
        for results in self.suites.values_mut() {
            let gone = outcome == Outcome::Whole
                && results.fault.is_none()
                && (results.ended || !results.begun);
            results
                .tests
                .retain(|_, result| !(gone && result.state == State::Running));
            for result in results.tests.values_mut() {
                if result.state == State::Running {
                    result.state = State::NotRun;
                }
            }
        }
        self.suites
            .retain(|_, results| results.fault.is_some() || !results.tests.is_empty());
    }
}

// ========================================================================
// Selection
// ========================================================================

impl Selection {
    /// Whether `name` is one of them, or a case of one.
    fn takes(&self, name: &str) -> bool {
        self.names.is_empty()
            || self.names.iter().any(|asked| match self.exact {
                true => name == asked || is_case_of(name, asked),
                false => name.contains(asked.as_str()),
            })
    }
}

// ========================================================================
// Suite
// ========================================================================

impl Suite {
    /// What people call it.
    pub fn title(&self) -> String {
        match self.selector.as_slice() {
            [] => self.package.clone(),
            [kind] if kind == "--lib" => self.package.clone(),
            [kind] => format!("{} {}", self.package, kind.trim_start_matches('-')),
            [.., name] => format!("{} {name}", self.package),
        }
    }

    /// Whether it is the tests in a crate's documentation.
    pub fn is_documentation(&self) -> bool {
        self.selector.iter().any(|arg| arg == "--doc")
    }

    /// What orders suites: by package, its own tests before the others.
    fn rank(&self) -> (Language, &str, bool, &[String], &Path) {
        (
            self.language,
            &self.package,
            self.is_documentation(),
            &self.selector,
            &self.dir,
        )
    }
}

impl Ord for Suite {
    fn cmp(&self, other: &Self) -> Ordering {
        let ranks = self.rank().cmp(&other.rank());
        ranks.then_with(|| self.source.cmp(&other.source))
    }
}

impl PartialOrd for Suite {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

// ========================================================================
// TestResult
// ========================================================================

impl TestResult {
    /// A test in `state` since the run started at `started`.
    fn new(state: State, started: SystemTime) -> Self {
        Self {
            message: Vec::new(),
            output_line: None,
            place: None,
            reported: None,
            started,
            state,
        }
    }

    /// Add `line` to why it failed, as far as there is room.
    pub(crate) fn say(&mut self, line: &str) {
        let blank = line.trim().is_empty() && self.message.is_empty();
        if self.message.len() < MAX_MESSAGE_LINES && !blank {
            self.message.push(line.trim_end().to_string());
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `case` names a case of the test `name`.
fn is_case_of(case: &str, name: &str) -> bool {
    case.strip_prefix(name)
        .is_some_and(|rest| CASE_MARKS.iter().any(|mark| rest.starts_with(mark)))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A suite of the package `package`.
    fn suite(package: &str) -> Arc<Suite> {
        Arc::new(Suite {
            dir: PathBuf::from("/w"),
            language: Language::Rust,
            package: package.to_string(),
            selector: vec!["--lib".to_string()],
            source: None,
        })
    }

    /// The tests `names` of `suite`.
    fn these(suite: &Arc<Suite>, names: &[&str]) -> Covers {
        Covers::These(vec![Selection {
            exact: true,
            names: names.iter().map(ToString::to_string).collect(),
            suite: suite.clone(),
        }])
    }

    #[test]
    fn test_a_failure_a_later_run_never_got_to_is_still_run_again() {
        let suite = suite("a");
        let start = SystemTime::UNIX_EPOCH;
        let mut results = Results::default();
        results.begin(&Covers::All(Language::Rust), start);
        results.begin_suite(&suite, 0);
        results.report(&suite, "one", State::Failed, 1);
        results.report(&suite, "two", State::Passed, 2);
        results.end_suite(&suite);
        results.end(Outcome::Whole);

        let failed = Covers::These(results.failed());
        assert_eq!(failed, these(&suite, &["one"]));
        results.begin(&failed, start + Duration::from_secs(1));
        assert_eq!(results.counts().running, 1, "only what is run again");
        results.end(Outcome::NotStarted);
        assert_eq!(results.counts().in_words(), "1 not run, 1 passed");
        assert_eq!(Covers::These(results.failed()), these(&suite, &["one"]));
        assert_eq!(results.last_counts().total(), 1);
    }

    #[test]
    fn test_a_test_that_is_gone_goes_only_when_its_suite_ran_to_its_end() {
        let (whole, crashed) = (suite("a"), suite("b"));
        let mut results = Results::default();
        let all = Covers::All(Language::Rust);
        results.begin(&all, SystemTime::UNIX_EPOCH);
        for suite in [&whole, &crashed] {
            results.report(suite, "gone", State::Passed, 0);
        }
        results.end(Outcome::Whole);
        results.begin(&all, SystemTime::UNIX_EPOCH);
        results.begin_suite(&whole, 0);
        results.end_suite(&whole);
        results.begin_suite(&crashed, 0);
        results.fail_suite(&crashed, "it died");
        results.end(Outcome::Whole);
        let left: Vec<&str> = results
            .suites()
            .map(|(suite, _)| suite.package.as_str())
            .collect();
        assert_eq!(left, ["b"]);
        assert_eq!(results.counts().in_words(), "1 failed, 1 not run");
    }

    #[test]
    fn test_a_file_s_test_stands_as_the_worst_of_its_cases() {
        let suite = suite("a");
        let mut results = Results::default();
        results.begin(&Covers::All(Language::Rust), SystemTime::UNIX_EPOCH);
        results.report(&suite, "m::tests::words", State::Passed, 0);
        results.report(&suite, "m::tests::word::case_1", State::Passed, 0);
        results.report(&suite, "m::tests::word::case_2", State::Failed, 0);
        results.report(&suite, "n::tests::word", State::Ignored, 0);
        let file = results.in_file(&suite, "m::");
        let state = |name: &str| file.of(name).map(|result| result.state);
        assert_eq!(state("tests::word"), Some(State::Failed));
        assert_eq!(state("tests::words"), Some(State::Passed));
        assert_eq!(state("tests::wor"), None);
    }
}

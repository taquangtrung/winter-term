//! What the window says of running tests, its wording and severity decided
//! here.

use winter_compile::task::PROJECT_TASKS;
use winter_model::editor::Notice;
use winter_test::{Counts, Refusal};

use crate::window::notice::sourced;

// ========================================================================
// Constants
// ========================================================================

/// What the notices are said to come from.
const SOURCE: &str = "Tests";

/// The commands a notice offers, by id and label.
const SHOW_TESTS: (&str, &str) = ("tests_panel", "Show Tests");
const SHOW_OUTPUT: (&str, &str) = ("output_panel", "Show Output");

// ========================================================================
// Data Structures
// ========================================================================

/// One message about running tests.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum TestNotice {
    /// A run ended with nothing failed.
    AllWell(Counts),
    /// The project's list could not be read, and why.
    BadOptions(String),
    /// A run ended with tests failed.
    Failed(Counts),
    /// The output of a run is no longer kept.
    NoOutput,
    /// The test is in none of its project's files.
    NoSource,
    /// The project has not been tested.
    NeverRun,
    /// A run ended without running any test.
    NoneRan,
    /// Nothing failed when last run.
    NothingFailed,
    /// No run is going on.
    NotRunning,
    /// The tests did not start.
    NotStarted,
    /// There is nothing to run.
    Refused(Refusal),
    /// A run started, by its command.
    Started(String),
    /// A run was stopped.
    Stopped,
}

// ========================================================================
// TestNotice Implementations
// ========================================================================

impl From<TestNotice> for Notice {
    fn from(notice: TestNotice) -> Self {
        use TestNotice::*;
        let built = match notice {
            AllWell(counts) => Notice::info(counts.in_words()),
            BadOptions(why) => Notice::error(format!("{PROJECT_TASKS}: {why}")),
            // A test that fails is news, not an error of Winter's.
            Failed(counts) => {
                Notice::warning(counts.in_words()).with_action(SHOW_TESTS.0, SHOW_TESTS.1)
            }
            NoOutput => Notice::info("the run's output is no longer kept").unlogged(),
            NoSource => Notice::info("this test is in none of its project's files").unlogged(),
            NeverRun => Notice::refusal("no tests have been run here: Test: Run All runs them"),
            NoneRan => Notice::warning("no test ran").with_action(SHOW_OUTPUT.0, SHOW_OUTPUT.1),
            NothingFailed => Notice::refusal("nothing failed when last run"),
            NotRunning => Notice::refusal("no tests are running"),
            NotStarted => Notice::warning("the tests did not start: their output says why")
                .with_action(SHOW_OUTPUT.0, SHOW_OUTPUT.1),
            Refused(refusal) => Notice::refusal(refusal.to_string()),
            Started(command) => Notice::info(format!("running {command}")).unlogged(),
            Stopped => Notice::info("stopped"),
        };
        sourced(built, Some(SOURCE.to_string()))
    }
}

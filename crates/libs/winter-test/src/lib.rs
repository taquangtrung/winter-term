//! Running a project's tests: which tests a text holds, the command that
//! runs them, and what its output says of each. Nothing here draws, and
//! only Cargo is ever started, to be asked what a workspace holds.
//!
//! - [`find`]: the tests in a text.
//! - [`plan`]: the command for what is asked to run.
//! - [`project`]: which package and module a file's tests belong to.
//! - [`read`]: a run's output, line by line, into results.
//! - [`results`]: what is known of each test.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod find;
pub mod plan;
pub mod project;
pub mod read;
pub mod results;

pub use find::{Found, Language};
pub use plan::{At, FileText, Options, Plan, Refusal, Scope};
pub use project::{Located, Project};
pub use read::{Ending, Reader};
pub use results::{
    Counts, Covers, FileResults, Outcome, Place, Results, Selection, State, Suite, TestId,
    TestResult,
};

//! A run's output, read a line at a time into results.

mod cargo;
mod go;
mod pytest;

use crate::project::Project;
use crate::results::{Outcome, Results};

use self::cargo::CargoReader;
use self::go::GoReader;
use self::pytest::PytestReader;

// ========================================================================
// Data Structures
// ========================================================================

/// How the command of a run ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ending {
    /// It said something failed.
    Failed,
    /// It said all is well.
    Passed,
    /// It was stopped.
    Stopped,
}

/// Reads the output of one run.
#[derive(Debug)]
pub struct Reader {
    /// The line read next, counted from 0.
    at: usize,
    /// What reads the runner's own words.
    words: Words,
}

/// The words of each test runner.
#[derive(Debug)]
enum Words {
    Cargo(CargoReader),
    Go(GoReader),
    Pytest(PytestReader),
}

// ========================================================================
// Reader
// ========================================================================

impl Reader {
    /// A reader of a run of `project`'s tests.
    pub fn new(project: &Project) -> Self {
        let words = match project {
            Project::Go(module) => Words::Go(GoReader::new(module.clone())),
            Project::Python(dir) => Words::Pytest(PytestReader::new(dir.clone())),
            Project::Rust(workspace) => Words::Cargo(CargoReader::new(workspace.clone())),
        };
        Self { at: 0, words }
    }

    /// How many lines it has read, those skipped included.
    pub fn at(&self) -> usize {
        self.at
    }

    /// Go on from the line `at`: the ones before it are gone.
    pub fn skip_to(&mut self, at: usize) {
        self.at = self.at.max(at);
    }

    /// Take the next line of the output into `results`.
    pub fn read(&mut self, line: &str, results: &mut Results) {
        match &mut self.words {
            Words::Cargo(reader) => reader.read(line, self.at, results),
            Words::Go(reader) => reader.read(line, self.at, results),
            Words::Pytest(reader) => reader.read(line, self.at, results),
        }
        self.at += 1;
    }

    /// The command ended as `ending` says: settle what became of the tests
    /// it did not report.
    pub fn end(&mut self, ending: Ending, results: &mut Results) {
        let started = match &mut self.words {
            Words::Cargo(reader) => reader.has_started(),
            Words::Go(reader) => reader.has_started(),
            Words::Pytest(reader) => {
                if ending != Ending::Stopped {
                    reader.end(results);
                }
                reader.has_started()
            }
        };
        results.end(match ending {
            Ending::Stopped => Outcome::Stopped,
            Ending::Failed if !started => Outcome::NotStarted,
            Ending::Failed | Ending::Passed => Outcome::Whole,
        });
    }
}

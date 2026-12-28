//! What `go test -v` prints: each test as it starts and ends, with what it
//! wrote between, and its package only once all of it is done.

use std::path::Path;

use crate::project::GoModule;
use crate::results::{Place, Results, State};

// ========================================================================
// Constants
// ========================================================================

/// How a line that says a test ended starts, and how it ended.
const ENDS: [(&str, State); 3] = [
    ("--- FAIL: ", State::Failed),
    ("--- PASS: ", State::Passed),
    ("--- SKIP: ", State::Ignored),
];

/// What a package that failed before any test says in place of its time.
const NOT_RUN: [(&str, &str); 2] = [
    ("[build failed]", "it did not build"),
    ("[setup failed]", "its packages could not be read"),
];

/// How a file of Go's tests ends, before a line's number.
const TEST_FILE_LINE: &str = "_test.go:";

// ========================================================================
// Data Structures
// ========================================================================

/// Reads `go test -v`'s output.
#[derive(Debug)]
pub(super) struct GoReader {
    /// The test whose output is being read, by its place among the held.
    current: Option<usize>,
    /// The tests of the package being run, which is not named yet.
    held: Vec<Held>,
    /// Whether a panic is being told of, whose stack says where.
    in_panic: bool,
    module: GoModule,
    /// Whether any package has been told of.
    started: bool,
}

/// A test of a package not named yet.
#[derive(Debug)]
struct Held {
    /// The line it started at.
    at: usize,
    /// What it wrote.
    lines: Vec<String>,
    name: String,
    /// The file and line it last named.
    place: Option<(String, u32)>,
    /// How it ended; `None` while it has not.
    state: Option<State>,
}

// ========================================================================
// GoReader
// ========================================================================

impl GoReader {
    /// A reader of a run in `module`.
    pub(super) fn new(module: GoModule) -> Self {
        Self {
            current: None,
            held: Vec::new(),
            in_panic: false,
            module,
            started: false,
        }
    }

    /// Whether any package has been told of.
    pub(super) fn has_started(&self) -> bool {
        self.started
    }

    /// Take the output's line `at`.
    pub(super) fn read(&mut self, line: &str, at: usize, results: &mut Results) {
        let said = line.trim_start();
        if let Some(event) = said.strip_prefix("=== ") {
            let (event, name) = event.split_once(' ').unwrap_or((event, ""));
            // Any but a pause has the test go on.
            if event != "PAUSE" {
                self.current = Some(self.hold(name.trim(), at));
            }
            return;
        }
        let ended = ENDS.iter().find_map(|(start, state)| {
            let name = said.strip_prefix(start)?;
            Some((
                name.rsplit_once(" (").map_or(name, |(name, _)| name),
                *state,
            ))
        });
        if let Some((name, state)) = ended {
            let test = self.hold(name, at);
            self.held[test].state = Some(state);
            self.current = Some(test);
            return;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["ok" | "FAIL", package, rest @ ..] if !line.starts_with(' ') => {
                self.end_package(package, words[0] == "FAIL", rest, at, results);
            }
            ["?", _, ..] | ["PASS" | "FAIL"] => {}
            _ => self.write(line),
        }
    }

    /// The place among the held of the test `name`, met at the line `at`.
    fn hold(&mut self, name: &str, at: usize) -> usize {
        if let Some(held) = self.held.iter().position(|held| held.name == name) {
            return held;
        }
        self.held.push(Held {
            at,
            lines: Vec::new(),
            name: name.to_string(),
            place: None,
            state: None,
        });
        self.held.len() - 1
    }

    /// Take `line` as written by the test being read.
    fn write(&mut self, line: &str) {
        let Some(test) = self.current.and_then(|test| self.held.get_mut(test)) else {
            return;
        };
        if line.starts_with("panic: ") {
            self.in_panic = true;
            test.place = None;
        }
        if self.in_panic {
            if test.place.is_none() && line.contains(TEST_FILE_LINE) {
                test.place = place_in(line);
            }
            if !line.starts_with("panic: ") {
                return;
            }
        } else if let Some(place) = place_in(line) {
            test.place = Some(place);
        }
        test.lines.push(line.trim().to_string());
    }

    /// The package `package` is done, `failed` or not: its tests are what
    /// is held.
    fn end_package(
        &mut self,
        package: &str,
        failed: bool,
        rest: &[&str],
        at: usize,
        results: &mut Results,
    ) {
        self.started = true;
        self.in_panic = false;
        let suite = self.module.suite(package);
        let held = std::mem::take(&mut self.held);
        let running = self.current.take();
        let any_failed = held.iter().any(|held| held.state == Some(State::Failed));
        results.begin_suite(&suite, held.first().map_or(at, |held| held.at));
        // The one going on when the package died is what it died of.
        let died_in = running.filter(|_| failed && !any_failed);
        for (index, held) in held.into_iter().enumerate() {
            let state = held.state.unwrap_or(match died_in {
                Some(test) if test == index => State::Failed,
                _ => State::NotRun,
            });
            results.report(&suite, &held.name, state, held.at);
            let Some(result) = results.result_mut(&suite, &held.name) else {
                continue;
            };
            if matches!(state, State::Failed | State::Ignored) {
                for line in &held.lines {
                    result.say(line);
                }
                result.place = held.place.map(|(file, line)| Place {
                    line,
                    path: suite.dir.join(file),
                });
            }
        }
        let rest = rest.join(" ");
        let not_run = NOT_RUN.iter().find(|(said, _)| rest.contains(said));
        match not_run {
            Some((_, why)) => results.fail_suite(&suite, *why),
            None if failed && !any_failed && died_in.is_none() => {
                results.fail_suite(&suite, "it failed outside its tests");
            }
            None => results.end_suite(&suite),
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The Go file and line `text` starts with, as `file.go:12`.
fn place_in(text: &str) -> Option<(String, u32)> {
    let (file, rest) = text.trim_start().split_once(".go:")?;
    if file.contains(' ') && !Path::new(file).is_absolute() {
        return None;
    }
    let digits = rest.split(|c: char| !c.is_ascii_digit()).next()?;
    Some((format!("{file}.go"), digits.parse().ok()?))
}
